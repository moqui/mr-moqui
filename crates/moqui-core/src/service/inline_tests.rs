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

//! The inline executor: async work drains on the calling thread, `callFuture()` runs at once.

use std::collections::BTreeMap;
use std::path::PathBuf;

use moqui_lib::object::Value;

use super::pool::ServicePools;
use crate::context::{BootOptions, ExecutionContext, ExecutionContextFactory, Executor};
use crate::entity::EntityFacade;

const SERVICES: &str = r#"<services>
    <service verb="inline" noun="Mark" authenticate="false">
        <in-parameters><parameter name="id"/><parameter name="after"/></in-parameters>
        <actions>
            <entity-find-one entity-name="moqui.test.TestEntity" value-field="prior">
                <field-map field-name="testId" from="after"/>
            </entity-find-one>
            <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
            <script>made.set("testId", id); made.set("testMedium", prior ? "seen" : "missing");</script>
            <entity-create value-field="made"/>
        </actions>
    </service>
    <service verb="inline" noun="Echo" authenticate="false" transaction="ignore">
        <in-parameters><parameter name="note"/></in-parameters>
        <out-parameters><parameter name="note"/></out-parameters>
    </service>
    <service verb="inline" noun="MarkOrFail" authenticate="false">
        <in-parameters><parameter name="id"/></in-parameters>
        <actions>
            <if condition="id == 'BAD'"><return error="true" message="bad row"/></if>
            <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
            <script>made.set("testId", id); made.set("testMedium", "made");</script>
            <entity-create value-field="made"/>
        </actions>
    </service>
    <service verb="inline" noun="Record" authenticate="false">
        <in-parameters><parameter name="id"/><parameter name="medium"/></in-parameters>
        <actions>
            <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
            <script>made.set("testId", id); made.set("testMedium", medium);</script>
            <entity-create value-field="made"/>
        </actions>
    </service>
    <service verb="inline" noun="RecordRows" authenticate="false">
        <in-parameters><parameter name="rowsIn" type="Map"/></in-parameters>
        <actions><service-call name="inline#Record" multi="true" in-map="rowsIn"/></actions>
    </service>
    <service verb="inline" noun="IgnoreFail" authenticate="false" transaction="ignore">
        <actions><return error="true" message="ignore failed"/></actions>
    </service>
    <service verb="inline" noun="Declared" authenticate="false">
        <in-parameters>
            <parameter name="items" type="List"/><parameter name="note" default-value="${defaultNote}"/>
        </in-parameters>
        <out-parameters><parameter name="count"/><parameter name="seen"/><parameter name="noteOut"/></out-parameters>
        <actions>
            <set field="count" from="items ? items.length : 0"/>
            <set field="seen" from="extra"/>
            <set field="noteOut" from="note"/>
        </actions>
    </service>
    <service verb="inline" noun="Undeclared" authenticate="false" validate="false">
        <out-parameters><parameter name="seen"/></out-parameters>
        <actions><set field="seen" from="extra"/></actions>
    </service>
    <service verb="inline" noun="ProbeAs" authenticate="false">
        <in-parameters><parameter name="id"/><parameter name="username"/></in-parameters>
        <actions>
            <script>ec.user.internalLoginUser(username)</script>
            <service-call name="inline#Probe" in-map="{id}"/>
        </actions>
    </service>
    <service verb="inline" noun="Probe" authenticate="false">
        <in-parameters><parameter name="id"/></in-parameters>
        <actions>
            <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
            <script>made.set("testId", id); made.set("testMedium", ec.user.hasPermission("PROBE_PERM") ? "Y" : "N");</script>
            <entity-create value-field="made"/>
        </actions>
    </service>
    <service verb="inline" noun="Follow" authenticate="false">
        <in-parameters><parameter name="id"/></in-parameters>
        <actions>
            <service-call name="inline#MarkOrFail" in-map="{id: id}"/>
            <script>for (const follow of [id + "-1", "BAD", id + "-2"])
                ec.service.special().name("inline#Told").parameters({id: follow}).runOnCommit()</script>
        </actions>
    </service>
    <service verb="inline" noun="Told" authenticate="false">
        <in-parameters><parameter name="id"/></in-parameters>
        <actions>
            <script>ec.message.addMessage(id + " by " + ec.user.username)</script>
            <service-call name="inline#MarkOrFail" in-map="{id: id}"/>
        </actions>
    </service>
    <service verb="inline" noun="NoCache" authenticate="false" no-tx-cache="true">
        <in-parameters><parameter name="id"/></in-parameters>
        <out-parameters><parameter name="found"/></out-parameters>
        <actions>
            <script>found = ec.entity.find("moqui.test.TestEntity").condition("testId", id).useCache(false).one() != null ? "Y" : "N"</script>
        </actions>
    </service>
</services>"#;

fn inline_context() -> (EntityFacade, ExecutionContext) {
    // A file of its own for each test: tests run at once, and one writing the file another reads is a parse error.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("moqui-svc-inline-executor-{}-{next}.xml", std::process::id()));
    std::fs::write(&path, SERVICES).unwrap();
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context_with("", ServicePools::inline());
    ctx.factory().set_entity(facade.clone());
    {
        let _entered = ctx.enter();
        let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    (facade, ctx)
}

fn mark(id: &str, after: &str) -> BTreeMap<String, Value> {
    let mut params = BTreeMap::new();
    params.insert("id".into(), Value::string(id));
    params.insert("after".into(), Value::string(after));
    params
}

fn medium(facade: &EntityFacade, id: &str) -> Option<String> {
    facade
        .find("moqui.test.TestEntity")
        .unwrap()
        .eq("testId", Value::string(id))
        .one()
        .unwrap()
        .and_then(|row| row.get("testMedium").and_then(Value::as_str).map(str::to_string))
}

#[test]
fn async_calls_wait_for_run_pending_and_run_in_order() {
    let (facade, ctx) = inline_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    super::async_call("inline#Mark", &mark("IA", "none")).unwrap();
    super::async_call("inline#Mark", &mark("IB", "IA")).unwrap();
    assert_eq!(ctx.factory().service_pools().pending(), 2);
    assert_eq!(medium(&facade, "IA"), None, "queued work ran early");
    assert_eq!(ctx.factory().run_pending(), 2);
    assert_eq!(medium(&facade, "IA").as_deref(), Some("missing"));
    assert_eq!(medium(&facade, "IB").as_deref(), Some("seen"));
    assert_eq!(ctx.factory().run_pending(), 0);
}

#[test]
fn leaving_the_outermost_context_drains() {
    let (facade, ctx) = inline_context();
    {
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        super::async_call("inline#Mark", &mark("IC", "none")).unwrap();
        {
            let _inner = ctx.enter();
        }
        assert_eq!(ctx.factory().service_pools().pending(), 1, "an inner guard drained");
    }
    assert_eq!(ctx.factory().service_pools().pending(), 0);
    assert_eq!(medium(&facade, "IC").as_deref(), Some("missing"));
}

#[test]
fn run_pending_waits_while_a_transaction_is_in_place() {
    let (facade, ctx) = inline_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let tx = facade.transactions_for("moqui.test.TestEntity").unwrap();
    assert!(tx.begin(None).unwrap());
    super::async_call("inline#Mark", &mark("ID", "none")).unwrap();
    assert_eq!(ctx.factory().run_pending(), 0);
    tx.commit().unwrap();
    assert_eq!(ctx.factory().run_pending(), 1);
    assert_eq!(medium(&facade, "ID").as_deref(), Some("missing"));
}

#[test]
fn a_framework_thread_leaving_its_context_leaves_the_queue_to_the_thread_that_drains_it() {
    let (facade, ctx) = inline_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    super::async_call("inline#Mark", &mark("FT", "none")).unwrap();
    // a framework thread enters and leaves an outermost context of the same factory, as the shell counts sender and
    // the agent observers do, while the test thread's own context is still entered
    let factory = std::sync::Arc::clone(ctx.factory());
    std::thread::Builder::new()
        .name("framework-thread-test".to_string())
        .spawn(crate::context::framework_thread(move || {
            let own = factory.new_context();
            let _entered = own.enter();
        }))
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(
        ctx.factory().service_pools().pending(),
        1,
        "the framework thread ran the queued work"
    );
    assert_eq!(medium(&facade, "FT"), None);
    assert_eq!(ctx.factory().run_pending(), 1);
    assert_eq!(medium(&facade, "FT").as_deref(), Some("missing"));
}

#[test]
fn an_after_commit_hook_of_a_force_new_runs_no_queued_work_before_the_outer_transaction_resumes() {
    let (facade, ctx) = inline_context();
    let tx = facade.transactions_for("moqui.test.TestEntity").unwrap();
    assert!(tx.begin(None).unwrap());
    {
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        super::async_call("inline#Mark", &mark("FN", "none")).unwrap();
    }
    assert_eq!(
        ctx.factory().service_pools().pending(),
        1,
        "the outer transaction is in place"
    );
    let factory = std::sync::Arc::clone(ctx.factory());
    let in_hook = std::sync::Arc::new(std::sync::Mutex::new(None));
    tx.run(crate::transaction::TransactionAttribute::ForceNew, None, || {
        let (factory, in_hook) = (std::sync::Arc::clone(&factory), std::sync::Arc::clone(&in_hook));
        // as the after-commit fallbacks do (notify deliver_after_commit, chat send_push), where no context is entered:
        // the hook's context is the thread's outermost, and the outer frame is still suspended while it runs
        tx.on_commit(move || {
            let own = factory.new_context();
            drop(own.enter());
            *moqui_lib::sync::lock(&in_hook) = Some(factory.service_pools().pending());
        })
    })
    .unwrap();
    assert_eq!(
        *moqui_lib::sync::lock(&in_hook),
        Some(1),
        "the hook ran queued work with the outer transaction suspended"
    );
    assert!(tx.in_transaction(), "the outer transaction resumed");
    assert_eq!(ctx.factory().run_pending(), 0);
    tx.commit().unwrap();
    assert_eq!(ctx.factory().run_pending(), 1);
    assert_eq!(medium(&facade, "FN").as_deref(), Some("missing"));
}

#[test]
fn a_failed_queued_call_is_logged_and_the_rest_run() {
    let (facade, ctx) = inline_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    // As Java's `validateCall`, an unknown service is an error before anything is queued.
    assert!(super::async_call("inline#NoSuchService", &BTreeMap::new()).is_err());
    assert_eq!(ctx.factory().service_pools().pending(), 0);
    let mut bad = BTreeMap::new();
    bad.insert("id".into(), Value::string("BAD"));
    super::async_call("inline#MarkOrFail", &bad).unwrap();
    super::async_call("inline#Mark", &mark("IE", "none")).unwrap();
    assert_eq!(ctx.factory().run_pending(), 2);
    assert_eq!(medium(&facade, "IE").as_deref(), Some("missing"));
}

#[test]
fn call_future_and_start_future_run_at_once() {
    let (_facade, ctx) = inline_context();
    let _entered = ctx.enter();
    let mut params = BTreeMap::new();
    params.insert("note".into(), Value::string("hello"));
    let out = super::call_future("inline#Echo", &params).unwrap();
    assert_eq!(out.get("note").and_then(Value::as_str), Some("hello"));
    let mut future = super::start_future("inline#Echo", &params).unwrap();
    let out = future.get(None).unwrap().expect("settled");
    assert_eq!(out.get("note").and_then(Value::as_str), Some("hello"));
    assert!(super::call_future("inline#NoSuchService", &params).is_err());
    assert_eq!(ctx.factory().service_pools().pending(), 0);
}

#[test]
fn an_inline_boot_starts_no_pool_and_no_deadline_timer() {
    let runtime = std::env::temp_dir().join(format!("moqui-inline-boot-{}", std::process::id()));
    std::fs::create_dir_all(&runtime).unwrap();
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let factory = {
        let _lock = crate::user::session::cookie_property_lock();
        ExecutionContextFactory::boot_with_options(
            &runtime,
            &framework,
            BootOptions {
                executor: Executor::Inline,
                ..BootOptions::default()
            },
        )
        .expect("boot")
    };
    assert_eq!(factory.executor(), Executor::Inline);
    assert!(factory.service_pools().is_inline());
    assert_eq!(factory.service_pools().sizes(), (0, 0));
    factory.start_request_pool().unwrap();
    assert!(factory
        .request_pool()
        .try_submit(std::sync::Arc::clone(&factory), || Ok(()))
        .is_err());
    assert!(!crate::transaction::single_threaded() || cfg!(target_os = "emscripten"));
    let ctx = factory.new_context();
    {
        let _entered = ctx.enter();
        assert!(crate::transaction::single_threaded(), "the deadline timer would start");
    }
    drop(ctx);
    drop(factory);
    let _ = std::fs::remove_dir_all(&runtime);
}

#[test]
fn an_ignore_service_runs_in_the_callers_transaction_and_its_error_marks_it() {
    let (facade, ctx) = inline_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let tx = facade.transactions_for("moqui.test.TestEntity").unwrap();
    assert!(tx.begin(None).unwrap());
    super::sync("inline#IgnoreFail", &BTreeMap::new()).unwrap();
    assert!(tx.in_transaction(), "ignore left the caller's transaction in place");
    let err = tx.commit().expect_err("the caller's transaction is rollback-only");
    assert!(err.to_string().contains("inline#IgnoreFail"), "{err}");
    ctx.message().clear();
}

#[test]
fn a_no_tx_cache_service_sees_the_rows_the_caller_held() {
    let (facade, ctx) = inline_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let tx = facade.transactions_for("moqui.test.TestEntity").unwrap();
    tx.run(crate::transaction::TransactionAttribute::Cache, None, || {
        super::sync("inline#Mark", &mark("NC", "none"))?;
        assert!(tx.transaction_cache_active());
        let mut id = BTreeMap::new();
        id.insert("id".into(), Value::string("NC"));
        let out = super::sync("inline#NoCache", &id)?;
        assert_eq!(out.get("found"), Some(&Value::string("Y")));
        assert!(!tx.transaction_cache_active(), "no-tx-cache stops holding");
        Ok(())
    })
    .unwrap();
    assert_eq!(medium(&facade, "NC").as_deref(), Some("missing"));
}

#[test]
fn a_builder_changes_in_place_and_an_in_map_of_the_context_passes_it() {
    let (_facade, ctx) = inline_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    crate::script::run_actions(
        r#"<actions>
            <set field="note" value="from context"/>
            <service-call name="inline#Echo" in-map="context" out-map="viaContext"/>
            <service-call name="inline#Echo" in-map="true" out-map="viaTrue">
                <field-map field-name="note" value="from field map"/>
            </service-call>
            <script>(function () {
                const builder = ec.service.sync().name("inline#Echo");
                sameBuilder = builder.parameter("note", "chained") === builder;
                chained = builder.call().note;
                fromObject = ec.service.sync().name("inline#Echo").parameters({note: "from object"}).call().note;
            })()</script>
        </actions>"#,
    )
    .unwrap();
    for check in [
        "viaContext.note === 'from context'",
        "viaTrue.note === 'from field map'",
        "sameBuilder === true",
        "chained === 'chained'",
        "fromObject === 'from object'",
    ] {
        assert!(crate::script::eval_condition(check).unwrap(), "{check}");
    }
    crate::script::clear_context_stack();
}

/// An in-map of the context reads only the declared in-parameters for a service that validates its input
/// (plans/archive/Profiling3.md W2): a list the script just built arrives, a default still sees the caller's names, and
/// an undeclared name does not reach the body, while a service that does not validate still gets every name.
#[test]
fn an_in_map_of_the_context_passes_the_declared_names_or_all_without_validation() {
    let (_facade, ctx) = inline_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    crate::script::run_actions(
        r#"<actions>
            <set field="extra" value="not declared"/>
            <set field="defaultNote" value="from the caller"/>
            <script>items = []; items.push('a'); items.push('b')</script>
            <service-call name="inline#Declared" in-map="context" out-map="declared"/>
            <service-call name="inline#Undeclared" in-map="context" out-map="undeclared"/>
        </actions>"#,
    )
    .unwrap();
    for check in [
        "declared.count == 2",
        "declared.seen == null",
        "declared.noteOut === 'from the caller'",
        "undeclared.seen === 'not declared'",
    ] {
        assert!(crate::script::eval_condition(check).unwrap(), "{check}");
    }
    crate::script::clear_context_stack();
}

#[test]
fn a_multi_call_runs_each_row_in_one_transaction() {
    let (facade, ctx) = inline_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    crate::script::run_script(
        r#"ec.service.sync().name("inline#Mark").parameters({id_0: "MU0", after_0: "none", id_1: "MU1", after_1: "MU0",
            id_2: "MU2", after_2: "none", _useRowSubmit_2: "true"}).multi(true).call()"#,
    )
    .unwrap();
    assert_eq!(medium(&facade, "MU0").as_deref(), Some("missing"));
    assert_eq!(
        medium(&facade, "MU1").as_deref(),
        Some("seen"),
        "row 1 sees row 0 in the same transaction"
    );
    assert_eq!(
        medium(&facade, "MU2"),
        None,
        "a row that uses row submit without _rowSubmit_2 is skipped"
    );
    // An error in a row stops the rows and rolls back the ones before it.
    crate::script::run_script(
        r#"ec.service.sync().name("inline#MarkOrFail").parameters({id_0: "MV0", id_1: "BAD", id_2: "MV2"}).multi(true).call()"#,
    )
    .unwrap();
    assert!(
        ctx.message().errors().iter().any(|error| error.contains("bad row")),
        "{:?}",
        ctx.message().errors()
    );
    assert_eq!(medium(&facade, "MV0"), None, "row 0 rolled back with the failed row 1");
    assert_eq!(medium(&facade, "MV2"), None, "the rows after the error do not run");
    ctx.message().clear();
}

/// A multi call a screen transition makes takes a posted `name_N` only for a row field of the screen's multi forms and
/// never for a name the screen pinned, whatever plain value the request also sends (SEC-RTE-81: a post with
/// `userId=<own id>` and `userId_0=<another>` must not reach the other account). The services it calls keep Java's
/// order, the row's value first, and so does a multi call outside a transition.
#[test]
fn a_transition_multi_call_takes_rows_only_for_form_fields_and_never_for_a_pinned_name() {
    use super::call::{sync_multi, with_transition_rows, CallOptions, TransitionRows};
    let (facade, ctx) = inline_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let parameters = |id: &str, row: &str, plain: &str| -> BTreeMap<String, Value> {
        [("id_0", id), ("medium_0", row), ("medium", plain)]
            .into_iter()
            .map(|(name, value)| (name.to_string(), Value::string(value)))
            .collect()
    };
    let rule = |fields: Option<&[&str]>, pinned: &[&str]| TransitionRows {
        fields: fields.map(|fields| fields.iter().map(|name| (*name).to_string()).collect()),
        pinned: pinned.iter().map(|name| (*name).to_string()).collect(),
    };
    // pinned: the plain value, even when the request's plain value is the same (the same-value bypass)
    with_transition_rows(rule(None, &["medium"]), || {
        sync_multi(
            "inline#Record",
            &parameters("PIN0", "posted", "pinned"),
            &CallOptions::default(),
        )
        .unwrap();
    });
    assert_eq!(medium(&facade, "PIN0").as_deref(), Some("pinned"));
    // not a row field of the form: the plain value
    with_transition_rows(rule(Some(&["id"]), &[]), || {
        sync_multi(
            "inline#Record",
            &parameters("PIN1", "posted", "plain"),
            &CallOptions::default(),
        )
        .unwrap();
    });
    assert_eq!(medium(&facade, "PIN1").as_deref(), Some("plain"));
    // a row field, not pinned: the row's value
    with_transition_rows(rule(Some(&["id", "medium"]), &[]), || {
        sync_multi(
            "inline#Record",
            &parameters("PIN2", "posted", "plain"),
            &CallOptions::default(),
        )
        .unwrap();
    });
    assert_eq!(medium(&facade, "PIN2").as_deref(), Some("posted"));
    // outside a transition, and a service's own multi call inside one: Java's order
    sync_multi(
        "inline#Record",
        &parameters("PIN3", "own", "plain"),
        &CallOptions::default(),
    )
    .unwrap();
    assert_eq!(medium(&facade, "PIN3").as_deref(), Some("own"));
    with_transition_rows(rule(None, &["medium"]), || {
        let mut outer = BTreeMap::new();
        let rows: moqui_lib::object::ValueMap = parameters("PIN4", "own", "plain").into_iter().collect();
        outer.insert("rowsIn".to_string(), Value::Map(rows));
        super::sync("inline#RecordRows", &outer).unwrap();
    });
    assert_eq!(medium(&facade, "PIN4").as_deref(), Some("own"));
    assert!(ctx.message().errors().is_empty(), "{:?}", ctx.message().errors());
}

const AUTHZ_SERVICES: &str = r#"<services>
    <service verb="check" noun="Register">
        <in-parameters><parameter name="authzActionEnumId"/></in-parameters>
        <out-parameters><parameter name="authzTypeEnumId"/></out-parameters>
        <actions><set field="authzTypeEnumId" from="authzActionEnumId === 'AUTHZA_VIEW' ? 'AUTHZT_ALLOW' : 'AUTHZT_DENY'"/></actions>
    </service>
    <service verb="authz" noun="Whoami">
        <in-parameters>
            <parameter name="id" required="true"/>
            <parameter name="count" type="Integer"/>
            <parameter name="authUsername"/>
        </in-parameters>
        <actions>
            <entity-make-value entity-name="moqui.test.TestEntity" value-field="made"/>
            <script>made.set("testId", id); made.set("testMedium", ec.user.username + "/" + authUsername);</script>
            <entity-create value-field="made"/>
        </actions>
    </service>
    <service verb="call" noun="Whoami" authenticate="false">
        <actions>
            <service-call name="authz#Whoami"><field-map field-name="id" value="NESTED"/></service-call>
        </actions>
    </service>
    <service verb="explicit" noun="Whoami" authenticate="false">
        <actions><service-call name="authz#Whoami" disable-authz="true" in-map="{id: 'EXPLICIT'}"/></actions>
    </service>
    <service verb="create" noun="moqui.test.TestEntity" type="entity-auto" authenticate="false">
        <in-parameters><auto-parameters include="all"/></in-parameters>
    </service>
    <service verb="authz" noun="Register">
        <in-parameters><parameter name="id" required="true"/></in-parameters>
        <actions><script>ec.service.special().name("authz#Whoami").parameters({id: id}).registerOnCommit()</script></actions>
    </service>
    <service verb="open" noun="Register" authenticate="false">
        <in-parameters><parameter name="id" required="true"/></in-parameters>
    </service>
</services>"#;

/// An inline executor with service and entity authorization on, `authz#Whoami` allowed to the group `ASYNC_CALLERS`, and
/// two users: `asyncok` in that group and `asyncplain` in none. Nobody is allowed any entity, not even through
/// `create#moqui.test.TestEntity`, which needs no authentication; `call#Whoami`, which needs none either, calls
/// `authz#Whoami`. A third user, `asyncinherit`, may run `authz#Register`, whose authorization what it calls inherits,
/// and nothing else.
fn authz_context() -> (EntityFacade, ExecutionContext) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("moqui-svc-inline-authz-{}-{next}.xml", std::process::id()));
    std::fs::write(&path, AUTHZ_SERVICES).unwrap();
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context_with(
        r#"<moqui-conf><artifact-execution-facade>
            <artifact-execution type="AT_SERVICE" authz-enabled="true"/>
            <artifact-execution type="AT_ENTITY" authz-enabled="true"/>
        </artifact-execution-facade></moqui-conf>"#,
        ServicePools::inline(),
    );
    ctx.factory().set_entity(facade.clone());
    {
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        let failures = crate::service::lint(std::slice::from_ref(&path)).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
        let create = |entity: &str, pairs: &[(&str, &str)]| {
            let mut row = facade.make_value(entity).unwrap();
            for (name, value) in pairs {
                row.set(*name, Value::string(*value));
            }
            row.create(&facade).unwrap();
        };
        for user in ["asyncok", "asyncplain", "asyncinherit"] {
            create("moqui.security.UserAccount", &[("userId", user), ("username", user)]);
        }
        let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
        member.set("userId", Value::string("asyncok"));
        member.set("userGroupId", Value::string("ASYNC_CALLERS"));
        member.set(
            "fromDate",
            moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
        );
        member.create(&facade).unwrap();
        let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
        member.set("userId", Value::string("asyncinherit"));
        member.set("userGroupId", Value::string("REGISTER_CALLERS"));
        member.set(
            "fromDate",
            moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
        );
        member.create(&facade).unwrap();
        create(
            "moqui.security.ArtifactGroup",
            &[("artifactGroupId", "REGISTER_SERVICES")],
        );
        create(
            "moqui.security.ArtifactGroupMember",
            &[
                ("artifactGroupId", "REGISTER_SERVICES"),
                ("artifactName", "authz#Register"),
                ("artifactTypeEnumId", "AT_SERVICE"),
                ("nameIsPattern", "N"),
                ("inheritAuthz", "Y"),
            ],
        );
        create(
            "moqui.security.ArtifactAuthz",
            &[
                ("artifactAuthzId", "REGISTER_ALLOW"),
                ("userGroupId", "REGISTER_CALLERS"),
                ("artifactGroupId", "REGISTER_SERVICES"),
                ("authzTypeEnumId", "AUTHZT_ALLOW"),
                ("authzActionEnumId", "AUTHZA_ALL"),
            ],
        );
        create("moqui.security.ArtifactGroup", &[("artifactGroupId", "ASYNC_SERVICES")]);
        create(
            "moqui.security.ArtifactGroupMember",
            &[
                ("artifactGroupId", "ASYNC_SERVICES"),
                ("artifactName", "authz#Whoami"),
                ("artifactTypeEnumId", "AT_SERVICE"),
                ("nameIsPattern", "N"),
                ("inheritAuthz", "N"),
            ],
        );
        create(
            "moqui.security.ArtifactAuthz",
            &[
                ("artifactAuthzId", "ASYNC_ALLOW"),
                ("userGroupId", "ASYNC_CALLERS"),
                ("artifactGroupId", "ASYNC_SERVICES"),
                ("authzTypeEnumId", "AUTHZT_ALLOW"),
                ("authzActionEnumId", "AUTHZA_ALL"),
            ],
        );
    }
    (facade, ctx)
}

fn whoami(id: &str) -> BTreeMap<String, Value> {
    let mut params = BTreeMap::new();
    params.insert("id".into(), Value::string(id));
    params
}

/// As Java's `validateCall`, a caller who may not run the service cannot queue it.
#[test]
fn an_async_call_the_caller_may_not_run_is_refused_before_it_is_queued() {
    let (facade, ctx) = authz_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncplain").unwrap();
    let _disabled = ctx.disable_authz();
    let err = super::async_call("authz#Whoami", &whoami("NO1")).unwrap_err();
    assert_eq!(
        crate::context::ErrorKind::of(&err),
        crate::context::ErrorKind::Unauthorized,
        "{err}"
    );
    assert!(super::call_future("authz#Whoami", &whoami("NO2")).is_err());
    assert_eq!(ctx.factory().service_pools().pending(), 0);
    crate::user::logout().unwrap();
    assert_eq!(ctx.factory().run_pending(), 0);
    let _authz = ctx.disable_authz();
    assert_eq!(medium(&facade, "NO1"), None);
    assert_eq!(medium(&facade, "NO2"), None);
}

#[test]
fn nested_authorization_uses_the_service_answer_even_under_a_disabled_parent() {
    for (row_type, action, answer) in [
        ("AUTHZT_ALWAYS", "all", "AUTHZT_DENY"),
        ("AUTHZT_DENY", "view", "AUTHZT_ALLOW"),
    ] {
        let (facade, ctx) = authz_context();
        let _entered = ctx.enter();
        let _disabled = ctx.disable_authz();
        let mut grant = facade.make_value("moqui.security.ArtifactAuthz").unwrap();
        grant.set("artifactAuthzId", Value::string("REGISTER_ALLOW"));
        grant.set("authzTypeEnumId", Value::string(row_type));
        grant.set("authzServiceName", Value::string("check#Register"));
        grant.update(&facade).unwrap();
        crate::user::internal_login_user("asyncinherit").unwrap();
        ctx.push_sync_service("authz#Register", action, crate::context::Authz::Required, &whoami("TEST"))
            .unwrap();
        assert_eq!(ctx.top_authz_info().unwrap().authz_type.as_deref(), Some(answer));
        let _checked = ctx.require_authz();
        let child = crate::user::authorize_unrecorded("AT_SERVICE", "authz#Whoami", "view");
        assert_eq!(child.is_ok(), answer == "AUTHZT_ALLOW");
        ctx.pop().unwrap();
    }
}

#[test]
fn a_spec_fixture_allows_nested_work_only_for_its_actor_and_never_a_probe_or_queue() {
    let (facade, runtime) = authz_context();
    let ctx = runtime.factory().new_spec_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncplain").unwrap();
    assert!(!ctx.script_disable_authz());
    super::sync("call#Whoami", &BTreeMap::new()).unwrap();
    assert!(medium(&facade, "NESTED").is_some());
    {
        let _checked = ctx.require_authz();
        ctx.push("AT_SERVICE", "outer", "all");
        ctx.push_sync_service("authz#Whoami", "all", crate::context::Authz::Required, &whoami("NO"))
            .unwrap();
        assert!(ctx.top_authz_info().unwrap().spec_fixture);
        assert!(crate::user::authorize_unrecorded("AT_SERVICE", "authz#Whoami", "all").is_err());
        assert!(super::async_call("authz#Whoami", &whoami("NO")).is_err());
        assert!(super::register_on_end("authz#Whoami", &whoami("NO"), super::OnEnd::Commit).is_err());
        ctx.pop().unwrap();
        ctx.pop().unwrap();
    }
    ctx.script_enable_authz();
    assert!(super::sync("call#Whoami", &BTreeMap::new()).is_err());
    ctx.message().clear();
    ctx.script_disable_authz();
    crate::user::internal_login_user("asyncinherit").unwrap();
    ctx.push("AT_SERVICE", "outer", "all");
    ctx.push_sync_service("authz#Whoami", "all", crate::context::Authz::Required, &whoami("OK"))
        .unwrap();
    let frame = ctx.top_authz_info().unwrap();
    assert!(frame.spec_fixture);
    assert_eq!(frame.user_id, "asyncinherit");
    ctx.pop().unwrap();
    crate::user::internal_login_user("asyncplain").unwrap();
    ctx.pop().unwrap();
    assert!(super::sync("call#Whoami", &BTreeMap::new()).is_err());
    ctx.message().clear();
    assert!(ctx.script_disable_authz(), "the spec's root guard is still held");
    ctx.push("AT_SERVICE", "outer", "all");
    ctx.push_sync_service("authz#Whoami", "all", crate::context::Authz::Required, &whoami("OK"))
        .unwrap();
    assert!(ctx.top_authz_info().unwrap().spec_fixture);
    ctx.pop().unwrap();
    ctx.pop().unwrap();
}

#[test]
fn a_same_user_device_cannot_take_a_spec_fixture() {
    let (_, runtime) = authz_context();
    let ctx = runtime.factory().new_spec_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncplain").unwrap();
    ctx.script_disable_authz();
    let device = crate::user::device::DeviceScope {
        device_id: "display".into(),
        route_group_id: "route".into(),
        artifact_group_id: "kiosk".into(),
        parameter: None,
    };
    crate::user::session::enter_device("asyncplain", "asyncplain", std::sync::Arc::new(device));
    assert!(super::sync("call#Whoami", &BTreeMap::new()).is_err());
    ctx.message().clear();
    crate::user::session::leave_device();
    assert!(super::sync("call#Whoami", &BTreeMap::new()).is_err());
}

#[test]
fn only_an_explicit_root_spec_builder_can_start_a_one_call_fixture() {
    let (facade, runtime) = authz_context();
    let ctx = runtime.factory().new_spec_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncplain").unwrap();
    let script = r#"ec.service.sync().name("call#Whoami").disableAuthz().call()"#;
    ctx.push("AT_SERVICE", "outer", "all");
    assert!(crate::script::run_script(script).is_err());
    ctx.pop().unwrap();
    ctx.message().clear();
    let nested = || {
        let _disabled = ctx.disable_authz();
        medium(&facade, "NESTED")
    };
    assert_eq!(nested(), None);
    crate::script::run_script(script).unwrap();
    assert!(nested().is_some());
    let error = super::sync("call#Whoami", &BTreeMap::new()).unwrap_err();
    assert_eq!(error.kind(), crate::context::ErrorKind::Unauthorized);
}

#[test]
fn a_spec_fixture_never_overrides_a_deny_or_grants_a_rust_bypass() {
    let (facade, runtime) = authz_context();
    let ctx = runtime.factory().new_spec_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncplain").unwrap();
    let options = super::call::CallOptions {
        disable_authz: true,
        ..Default::default()
    };
    let error = super::call::sync_with("call#Whoami", &BTreeMap::new(), &options).unwrap_err();
    assert_eq!(error.kind(), crate::context::ErrorKind::Unauthorized);
    ctx.message().clear();
    {
        let _disabled = ctx.disable_authz();
        let mut grant = facade.make_value("moqui.security.ArtifactAuthz").unwrap();
        grant.set("artifactAuthzId", Value::string("ASYNC_ALLOW"));
        grant.set("authzTypeEnumId", Value::string("AUTHZT_DENY"));
        grant.update(&facade).unwrap();
    }
    crate::user::internal_login_user("asyncok").unwrap();
    ctx.script_disable_authz();
    let error = super::sync("call#Whoami", &BTreeMap::new()).unwrap_err();
    assert_eq!(error.kind(), crate::context::ErrorKind::Unauthorized, "{error}");
    assert!(error.message().contains("authz#Whoami"), "{error}");
    assert_eq!(medium(&facade, "NESTED"), None);
}

#[test]
fn disabled_parent_does_not_disable_a_nested_call_for_a_user() {
    let (facade, ctx) = authz_context();
    let _entered = ctx.enter();
    let _disabled = ctx.disable_authz();
    crate::user::internal_login_user("asyncplain").unwrap();
    let error = super::sync("call#Whoami", &BTreeMap::new()).unwrap_err();
    assert_eq!(error.kind(), crate::context::ErrorKind::Unauthorized, "{error}");
    assert!(ctx.authz_disabled());
    assert_eq!(medium(&facade, "NESTED"), None);
    super::sync("explicit#Whoami", &BTreeMap::new()).unwrap();
    assert!(medium(&facade, "EXPLICIT").is_some());
    crate::user::logout().unwrap();
    super::sync("call#Whoami", &BTreeMap::new()).unwrap();
    assert!(medium(&facade, "NESTED").is_some(), "unattended system maintenance");
}

#[test]
fn only_an_unrestricted_install_load_can_queue_system_work_while_signed_in() {
    use crate::entity::load_feed::{load_entity_data, LoadOptions};
    let (facade, ctx) = authz_context();
    super::eca_rules::install(
        ctx.factory(),
        super::eca_rules::from_xml(
            r#"<secas>
                <seca service="authz#Register" when="tx-commit">
                    <actions>
                        <script>ec.user.internalLoginUser('asyncplain')</script>
                        <service-call name="authz#Whoami" in-map="{id: 'NESTED-INSTALL'}"/>
                    </actions>
                </seca>
                <seca service="authz#Whoami" when="tx-commit">
                    <actions><service-call name="create#moqui.test.TestEntity" in-map="{testId: 'RULE-' + id, testMedium: 'done'}"/></actions>
                </seca>
            </secas>"#,
            "",
        ),
    );
    let _entered = ctx.enter();
    let _disabled = ctx.disable_authz();
    crate::user::internal_login_user("asyncplain").unwrap();
    let error = super::sync("authz#Whoami", &whoami("USER")).unwrap_err();
    assert_eq!(error.kind(), crate::context::ErrorKind::Unauthorized, "{error}");
    assert_eq!(medium(&facade, "USER"), None, "a refused registration rolls back");
    assert_eq!(ctx.factory().service_pools().pending(), 0);
    let file = std::env::temp_dir().join(format!("authz-queue-load-{}.xml", std::process::id()));
    std::fs::write(
        &file,
        r#"<entity-facade-xml type="demo"><authz-Whoami id="LOAD"/><authz-Register id="DEFERRED"/></entity-facade-xml>"#,
    )
    .unwrap();
    let load = load_entity_data(&facade, file.to_str().unwrap(), &LoadOptions::default()).unwrap();
    std::fs::remove_file(file).unwrap();
    assert!(load.failures.is_empty(), "{:?}", load.failures);
    assert!(super::async_call("authz#Whoami", &whoami("AFTER")).is_err());
    crate::user::logout().unwrap();
    ctx.factory().run_pending();
    assert_eq!(medium(&facade, "RULE-LOAD").as_deref(), Some("done"));
    assert!(medium(&facade, "DEFERRED").is_some());
    assert_eq!(medium(&facade, "RULE-DEFERRED").as_deref(), Some("done"));
    assert_eq!(medium(&facade, "RULE-NESTED-INSTALL").as_deref(), Some("done"));
    assert_eq!(medium(&facade, "RULE-USER"), None);
}

#[test]
fn queued_calls_never_carry_alternate_credentials() {
    let (_facade, ctx) = authz_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncok").unwrap();
    let mut parameters = whoami("NO");
    parameters.insert("authPassword".into(), Value::string("secret"));
    assert!(super::async_call("authz#Whoami", &parameters).is_err());
    parameters.remove("authPassword");
    parameters.insert(
        "authUserAccount".into(),
        Value::Map(
            [
                ("username".into(), Value::string("other")),
                ("currentPassword".into(), Value::string("secret")),
            ]
            .into_iter()
            .collect(),
        ),
    );
    assert!(super::async_call("authz#Whoami", &parameters).is_err());
    assert_eq!(ctx.factory().service_pools().pending(), 0);
}

/// The service grant does not inherit. Neither the queue nor the inline fallback may write an unauthorized row.
#[test]
fn an_authorized_async_call_still_checks_entity_access() {
    let (facade, ctx) = authz_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncok").unwrap();
    super::async_call("authz#Whoami", &whoami("OK1")).unwrap();
    assert_eq!(ctx.factory().service_pools().pending(), 1);
    crate::user::logout().unwrap();
    assert_eq!(ctx.factory().run_pending(), 1);
    {
        let _authz = ctx.disable_authz();
        assert_eq!(medium(&facade, "OK1"), None);
    }
    // Run now, as the inline executor runs a future.
    crate::user::internal_login_user("asyncok").unwrap();
    assert!(super::call_future("authz#Whoami", &whoami("OK2")).is_err());
    let _authz = ctx.disable_authz();
    assert_eq!(medium(&facade, "OK2"), None);
}

/// The active organization is rebuilt in a new worker context. A caller cannot run the internal hook, change
/// its own context by submitting work, or retarget the queued work by changing its preference.
#[test]
fn queued_scope_is_bound_to_the_submitted_target() {
    let path = std::env::temp_dir().join(format!("moqui-queued-scope-{}.xml", std::process::id()));
    std::fs::write(&path, r#"<services>
        <service verb="scope" noun="Queue" authenticate="false">
            <in-parameters><parameter name="parameters" type="Map"/><parameter name="submittedScope" type="Map"/></in-parameters>
            <out-parameters><parameter name="scope" type="Map"/></out-parameters>
            <actions><script>
                const org = submittedScope ? parameters.next : ec.user.context.activeOrgId
                scope = { area: "finance", organization: org }
                ec.user.context.activeOrgId = submittedScope ? org : "hook"
            </script></actions>
        </service>
        <service verb="read" noun="Target" authenticate="false">
            <in-parameters><parameter name="next"/></in-parameters>
            <out-parameters><parameter name="organization"/></out-parameters>
            <actions><set field="organization" from="ec.user.context.activeOrgId"/></actions>
        </service>
    </services>"#).unwrap();
    let facade = crate::testing::open();
    let ctx = ExecutionContextFactory::test_context_with(
        r#"<moqui-conf><user-facade><authz queued-context-service="scope#Queue"/></user-facade></moqui-conf>"#,
        ServicePools::inline(),
    );
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let failures = crate::service::lint(&[path]).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
    account.set("userId", Value::string("CALLER"));
    account.set("username", Value::string("caller"));
    account.create(&facade).unwrap();
    crate::user::internal_login_user("caller").unwrap();
    ctx.user_context().insert("activeOrgId".into(), Value::string("A"));
    assert!(super::sync("scope#Queue", &BTreeMap::new()).is_err());
    let run = |next: &str| super::call_future("read#Target", &BTreeMap::from([("next".into(), Value::string(next))]));
    assert_eq!(run("A").unwrap()["organization"], Value::string("A"));
    assert!(run("B").is_err());
    assert_eq!(ctx.user_context()["activeOrgId"], Value::string("A"));
    assert!(ctx.authz_disabled(), "the caller's guard is unchanged");
}

/// An ordinary job started by a user also checks the service, even under an enclosing disabled guard.
#[test]
fn a_manual_job_rechecks_its_caller_and_records_revocation() {
    let (facade, ctx) = authz_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut job = facade.make_value("moqui.service.job.ServiceJob").unwrap();
    job.set("jobName", Value::string("USER_JOB"));
    job.set("serviceName", Value::string("authz#Register"));
    job.create(&facade).unwrap();
    crate::user::internal_login_user("asyncplain").unwrap();
    assert!(super::jobs::run_job_now("USER_JOB", &whoami("DENIED")).is_err());
    crate::user::logout().unwrap();
    crate::user::internal_login_user("asyncinherit").unwrap();
    let run = super::jobs::run_job_now("USER_JOB", &whoami("REVOKED")).unwrap();
    crate::user::logout().unwrap();
    let mut grant = facade.make_value("moqui.security.ArtifactAuthz").unwrap();
    grant.set("artifactAuthzId", Value::string("REGISTER_ALLOW"));
    grant.delete(&facade).unwrap();
    assert_eq!(ctx.factory().run_pending(), 1);
    let history = facade
        .find("moqui.service.job.ServiceJobRun")
        .unwrap()
        .eq("jobRunId", Value::string(run))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(history.get("hasError"), Some(&Value::string("Y")));
    assert_eq!(medium(&facade, "REVOKED"), None);
}

/// A queued callback cannot keep a revoked parent grant. Revocation happens after registration but before the
/// transaction ends and the callback is placed in the queue.
#[test]
fn a_deferred_call_rechecks_the_grant_it_inherited() {
    let (facade, ctx) = authz_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncinherit").unwrap();
    let tx = facade.transactions_for("moqui.test.TestEntity").unwrap();
    assert!(tx.begin(None).unwrap());
    super::sync("authz#Register", &whoami("REVOKED")).unwrap();
    let _authz = ctx.disable_authz();
    let mut grant = facade.make_value("moqui.security.ArtifactAuthz").unwrap();
    grant.set("artifactAuthzId", Value::string("REGISTER_ALLOW"));
    grant.delete(&facade).unwrap();
    tx.commit().unwrap();
    assert_eq!(ctx.factory().run_pending(), 1);
    assert_eq!(medium(&facade, "REVOKED"), None);
}

/// `runOnCommit`: the service runs on the caller's thread as soon as the transaction has committed, as the user who
/// registered it and in a transaction of its own, with its messages for the caller; one that fails undoes neither the
/// change nor the others, and is no error of the caller's. A change rolled back is followed by nothing.
#[test]
fn a_service_run_on_commit_follows_the_change_and_never_undoes_it() {
    let (facade, ctx) = prober_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("prober").unwrap();
    let id = |id: &str| BTreeMap::from([("id".to_string(), Value::string(id))]);
    let stored = |id: &str| {
        let _authz = ctx.disable_authz();
        medium(&facade, id)
    };
    let tx = facade.transactions_for("moqui.test.TestEntity").unwrap();
    assert!(tx.begin(None).unwrap());
    super::sync("inline#Follow", &id("F")).unwrap();
    assert!(ctx.message().messages().is_empty() && stored("F-1").is_none());
    tx.commit().unwrap();
    assert_eq!(
        ctx.message().messages(),
        ["F-1 by prober", "BAD by prober", "F-2 by prober"]
    );
    assert_eq!(ctx.message().errors_string(), "");
    for id in ["F", "F-1", "F-2"] {
        assert_eq!(stored(id).as_deref(), Some("made"), "{id}");
    }
    assert_eq!(crate::user::current_username().unwrap().as_deref(), Some("prober"));
    // the call's own transaction, inside one that is suspended for it
    assert!(tx.begin(None).unwrap());
    let options = super::call::CallOptions {
        require_new_transaction: Some(true),
        ..super::call::CallOptions::default()
    };
    super::call::sync_with("inline#Follow", &id("G"), &options).unwrap();
    assert_eq!(stored("G-2").as_deref(), Some("made"));
    super::sync("inline#Follow", &id("H")).unwrap();
    tx.rollback().unwrap();
    assert_eq!(stored("G").as_deref(), Some("made"));
    assert!(stored("H").is_none() && stored("H-1").is_none());
}

/// Registration binds the user before rollback. A disabled account is never retried as system work.
#[test]
fn a_rollback_callback_refuses_a_disabled_account() {
    let (facade, ctx) = prober_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("prober").unwrap();
    let tx = facade.transactions_for("moqui.test.TestEntity").unwrap();
    for id in ["OPEN", "CLOSED"] {
        assert!(tx.begin(None).unwrap());
        super::register_on_end("inline#Probe", &probe(id), super::OnEnd::Rollback).unwrap();
        tx.rollback().unwrap();
        if id == "CLOSED" {
            let _authz = ctx.disable_authz();
            let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
            account.set("userId", Value::string("prober"));
            account.set("disabled", Value::string("Y"));
            account.update(&facade).unwrap();
        }
        assert_eq!(ctx.factory().run_pending(), 1);
    }
    let _authz = ctx.disable_authz();
    assert_eq!(medium(&facade, "OPEN").as_deref(), Some("Y"));
    assert_eq!(medium(&facade, "CLOSED"), None);
}

/// An agent run's narrowing (user/withhold.rs) goes with its async work: a call queued, and a future run at once, see
/// the permission the user turned off as not held, as the run does; the caller's own call before the narrowing sees it.
#[test]
fn async_work_of_a_narrowed_run_keeps_the_narrowing() {
    let (facade, ctx) = prober_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("prober").unwrap();
    super::call_future("inline#Probe", &probe("PR0")).unwrap();
    // narrowed with no agent origin: the narrowing goes in an origin of its own
    crate::user::withhold::set_withheld(Some(probe_withheld()));
    super::async_call("inline#Probe", &probe("PR1")).unwrap();
    super::call_future("inline#Probe", &probe("PR2")).unwrap();
    ctx.set_agent_origin(Some(crate::context::AgentOrigin {
        mesh_session: None,
        floor_scope: None,
        agent_id: "assist".to_string(),
        run_id: Some("PROBE_RUN".to_string()),
        withheld: None,
    }));
    super::async_call("inline#Probe", &probe("PR3")).unwrap();
    super::call_future("inline#Probe", &probe("PR4")).unwrap();
    crate::user::logout().unwrap();
    ctx.set_agent_origin(None);
    assert_eq!(ctx.factory().run_pending(), 2);
    let _authz = ctx.disable_authz();
    assert_eq!(medium(&facade, "PR0").as_deref(), Some("Y"));
    for (id, what) in [
        ("PR1", "a queued call with no agent origin"),
        ("PR2", "a future with no agent origin"),
        ("PR3", "a queued call of the run"),
        ("PR4", "a future of the run"),
    ] {
        assert_eq!(medium(&facade, id).as_deref(), Some("N"), "{what} is narrowed");
    }
}

/// The id of a call of `inline#Probe`, who it ran as, and the scope of their credential.
type Ran = (String, Option<String>, Option<String>);

struct RanAs(std::sync::Mutex<Vec<Ran>>);

impl super::ServiceCallback for RanAs {
    fn receive_result(&self, context: &BTreeMap<String, Value>, _result: &BTreeMap<String, Value>) {
        let id = context
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if id.starts_with("HELD-") {
            let user = crate::user::current_username().unwrap();
            let floor = crate::user::withhold::floor_scope();
            self.0.lock().unwrap().push((id, user, floor));
        }
    }
    fn receive_error(&self, _context: &BTreeMap<String, Value>, _error: &moqui_lib::error::Error) {}
}

/// Submit `held` on a thread where `user` is signed in, which may run it too, and what came of it as it was told.
fn submitted_by(
    factory: &std::sync::Arc<ExecutionContextFactory>,
    user: &str,
    held: super::HeldCall,
) -> std::sync::mpsc::Receiver<super::HeldEnd> {
    let (told, ends) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let context = factory.new_context();
            let _entered = context.enter();
            crate::user::internal_login_user(user).unwrap();
            held.submit(move |end| told.send(end).unwrap()).unwrap();
        });
    });
    ends
}

/// A call held by a service that runs is its caller's whenever and by whomever it is submitted: their name, what was
/// withheld from them there, and the scope of their credential. One held with no user, by work that needs no
/// authorization, runs with none.
#[test]
fn a_held_call_runs_as_who_held_it() {
    let (facade, ctx) = prober_context();
    let _entered = ctx.enter();
    {
        let _authz = ctx.disable_authz();
        let mut other = facade.make_value("moqui.security.UserAccount").unwrap();
        other.set("userId", Value::string("other"));
        other.set("username", Value::string("other"));
        other.create(&facade).unwrap();
    }
    let ran = std::sync::Arc::new(RanAs(std::sync::Mutex::new(Vec::new())));
    super::register_callback("inline#Probe", ran.clone());
    let hold = |id: &str| super::hold_call("inline#Probe", &probe(id)).unwrap().unwrap();
    crate::user::internal_login_user("prober").unwrap();
    let whole = hold("HELD-1");
    crate::user::withhold::set_withheld(Some(probe_withheld()));
    ctx.push_sync_service(
        "inline#Mark",
        "all",
        crate::context::Authz::NotRequired,
        &BTreeMap::new(),
    )
    .unwrap();
    let narrowed = hold("HELD-2");
    crate::user::withhold::set_credential_floor("dav");
    let floored = hold("HELD-3");
    ctx.pop().unwrap();
    crate::user::logout().unwrap();
    let of_nobody = {
        let _authz = ctx.disable_authz();
        hold("HELD-4")
    };
    assert_eq!(ctx.factory().service_pools().pending(), 0, "none is queued yet");
    for held in [whole, narrowed, floored, of_nobody] {
        let ends = submitted_by(ctx.factory(), "other", held);
        ctx.factory().run_pending();
        assert_eq!(ends.try_recv(), Ok(super::HeldEnd::Ran));
    }
    let prober = || Some("prober".to_string());
    assert_eq!(
        *ran.0.lock().unwrap(),
        [
            ("HELD-1".to_string(), prober(), None),
            ("HELD-2".to_string(), prober(), None),
            ("HELD-3".to_string(), prober(), Some("dav".to_string())),
            ("HELD-4".to_string(), None, None),
        ]
    );
    let _authz = ctx.disable_authz();
    let seen = ["HELD-1", "HELD-2", "HELD-3", "HELD-4"].map(|id| medium(&facade, id).unwrap_or_default());
    assert_eq!(seen, ["Y", "N", "N", "N"]);
}

/// A held call is checked again when it runs: one whose account was disabled since, or whose grant was taken away, is
/// refused, and what submitted it hears that. One that is never submitted is told of nowhere.
#[test]
fn a_held_call_is_refused_once_its_caller_may_not_run_it() {
    for disable in [true, false] {
        let (facade, ctx) = authz_context();
        let _entered = ctx.enter();
        crate::user::internal_login_user("asyncok").unwrap();
        let hold = || super::hold_call("authz#Whoami", &whoami("HELD")).unwrap().unwrap();
        let held = hold();
        drop(hold());
        crate::user::logout().unwrap();
        crate::user::internal_login_user("asyncplain").unwrap();
        assert!(super::hold_call("authz#Whoami", &whoami("NONE")).is_err());
        crate::user::logout().unwrap();
        let _authz = ctx.disable_authz();
        if disable {
            let mut account = facade.make_value("moqui.security.UserAccount").unwrap();
            account.set("userId", Value::string("asyncok"));
            account.set("disabled", Value::string("Y"));
            account.update(&facade).unwrap();
        } else {
            let mut grant = facade.make_value("moqui.security.ArtifactAuthz").unwrap();
            grant.set("artifactAuthzId", Value::string("ASYNC_ALLOW"));
            grant.delete(&facade).unwrap();
        }
        let ends = submitted_by(ctx.factory(), "asyncplain", held);
        ctx.factory().run_pending();
        assert_eq!(ends.try_recv(), Ok(super::HeldEnd::Failed), "disabled: {disable}");
        assert_eq!(medium(&facade, "HELD"), None);
    }
}

/// Work started with no user or as another user, in a scope of a narrowed caller or after their logout, signs the caller in
/// as narrow as they were there (user/session.rs `set_user`): a queued call and a future.
#[test]
fn async_work_that_signs_a_narrowed_caller_in_is_as_narrow() {
    let (facade, ctx) = prober_context();
    let _entered = ctx.enter();
    let probe_as = |id: &str| {
        let mut params = probe(id);
        params.insert("username".into(), Value::string("prober"));
        params
    };
    let start = |ids: [&str; 2]| {
        super::async_call("inline#ProbeAs", &probe_as(ids[0])).unwrap();
        super::call_future("inline#ProbeAs", &probe_as(ids[1])).unwrap();
    };
    crate::user::internal_login_user("prober").unwrap();
    crate::user::as_system(|| start(["PA0", "PA1"])).unwrap();
    crate::user::withhold::set_withheld(Some(probe_withheld()));
    crate::user::as_system(|| start(["PA2", "PA3"])).unwrap();
    crate::user::logout_local().unwrap();
    {
        let _authz = ctx.disable_authz();
        start(["PA4", "PA5"]);
    }
    assert_eq!(ctx.factory().run_pending(), 3);
    let _authz = ctx.disable_authz();
    let seen = ["PA0", "PA1", "PA2", "PA3", "PA4", "PA5"].map(|id| medium(&facade, id).unwrap_or_default());
    assert_eq!(seen, ["Y", "Y", "N", "N", "N", "N"]);
}

/// The tx-commit rules of a narrowed run's call run narrowed too, on the rules worker.
#[test]
fn tx_commit_rules_of_a_narrowed_run_keep_the_narrowing() {
    let (facade, ctx) = prober_context();
    super::eca_rules::install(
        ctx.factory(),
        super::eca_rules::from_xml(
            r#"<secas>
                <seca service="inline#Record" when="tx-commit">
                    <actions><service-call name="inline#Probe" in-map="{id: 'RULE-' + id}"/></actions>
                </seca>
            </secas>"#,
            "",
        ),
    );
    let _entered = ctx.enter();
    crate::user::internal_login_user("prober").unwrap();
    ctx.set_agent_origin(Some(crate::context::AgentOrigin {
        mesh_session: None,
        floor_scope: None,
        agent_id: "assist".to_string(),
        run_id: Some("PROBE_RUN".to_string()),
        withheld: Some(probe_withheld()),
    }));
    let tx = facade.transactions_for("moqui.test.TestEntity").unwrap();
    assert!(tx.begin(None).unwrap());
    let mut params = probe("TX1");
    params.insert("medium".into(), Value::string("row"));
    super::sync("inline#Record", &params).unwrap();
    tx.commit().unwrap();
    crate::user::logout().unwrap();
    ctx.set_agent_origin(None);
    ctx.factory().run_pending();
    let _authz = ctx.disable_authz();
    assert_eq!(medium(&facade, "TX1").as_deref(), Some("row"));
    assert_eq!(
        medium(&facade, "RULE-TX1").as_deref(),
        Some("N"),
        "the rule is narrowed"
    );
}

/// [`inline_context`] with the user `prober`, who holds `PROBE_PERM`, which `inline#Probe` records as Y or N.
fn prober_context() -> (EntityFacade, ExecutionContext) {
    let (facade, ctx) = inline_context();
    {
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        let create = |entity: &str, pairs: &[(&str, &str)]| {
            let mut row = facade.make_value(entity).unwrap();
            for (name, value) in pairs {
                row.set(*name, Value::string(*value));
            }
            if pairs.iter().any(|(name, _)| *name == "fromDate") {
                row.set(
                    "fromDate",
                    moqui_lib::object::basic_convert(&Value::I64(1_000), "Timestamp").value,
                );
            }
            row.create(&facade).unwrap();
        };
        create(
            "moqui.security.UserAccount",
            &[("userId", "prober"), ("username", "prober")],
        );
        create(
            "moqui.security.UserGroupMember",
            &[("userId", "prober"), ("userGroupId", "PROBERS"), ("fromDate", "")],
        );
        create(
            "moqui.security.UserGroupPermission",
            &[
                ("userGroupId", "PROBERS"),
                ("userPermissionId", "PROBE_PERM"),
                ("fromDate", ""),
            ],
        );
    }
    (facade, ctx)
}

fn probe(id: &str) -> BTreeMap<String, Value> {
    let mut params = BTreeMap::new();
    params.insert("id".into(), Value::string(id));
    params
}

fn probe_withheld() -> std::sync::Arc<crate::user::withhold::Withheld> {
    std::sync::Arc::new(crate::user::withhold::Withheld {
        permissions: ["PROBE_PERM".to_string()].into(),
        ..Default::default()
    })
}

/// As Java's `callSingle` rethrows `ArtifactAuthorizationException`, an authorization failure in a service's body is an
/// error of the call, not a recorded failure: the service needs no authorization, its entity write is refused.
#[test]
fn an_authorization_failure_in_the_body_is_still_an_error() {
    let (facade, ctx) = authz_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncok").unwrap();
    let mut params = BTreeMap::new();
    params.insert("testId".to_string(), Value::string("DENIED"));
    let err = super::sync("create#moqui.test.TestEntity", &params).unwrap_err();
    assert_eq!(
        crate::context::ErrorKind::of(&err),
        crate::context::ErrorKind::Unauthorized,
        "{err}"
    );
    assert!(ctx.message().errors().is_empty(), "{:?}", ctx.message().errors());
    crate::user::logout().unwrap();
    let _authz = ctx.disable_authz();
    assert_eq!(medium(&facade, "DENIED"), None);
}

/// The same for an inline body: the authorization failure of its entity write crosses the script with its kind, as
/// Java's `ArtifactAuthorizationException` passes through Groovy, so the call is an error and records nothing.
#[test]
fn an_authorization_failure_in_an_inline_body_is_still_an_error() {
    let (facade, ctx) = authz_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncok").unwrap();
    let err = super::sync("authz#Whoami", &whoami("INLINE")).unwrap_err();
    assert_eq!(
        crate::context::ErrorKind::of(&err),
        crate::context::ErrorKind::Unauthorized,
        "{err}"
    );
    assert!(ctx.message().errors().is_empty(), "{:?}", ctx.message().errors());
    crate::user::logout().unwrap();
    let _authz = ctx.disable_authz();
    assert_eq!(medium(&facade, "INLINE"), None);
}

/// A `service-call` the user may not make is thrown out of the calling body, as Java's call builder throws, so the
/// outer call is an authorization error too.
#[test]
fn a_service_call_the_user_may_not_make_fails_the_calling_service() {
    let (facade, ctx) = authz_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncplain").unwrap();
    let err = super::sync("call#Whoami", &BTreeMap::new()).unwrap_err();
    assert_eq!(
        crate::context::ErrorKind::of(&err),
        crate::context::ErrorKind::Unauthorized,
        "{err}"
    );
    assert!(ctx.message().errors().is_empty(), "{:?}", ctx.message().errors());
    crate::user::logout().unwrap();
    let _authz = ctx.disable_authz();
    assert_eq!(medium(&facade, "NESTED"), None);
}

/// The framework's denial of an entity write in a called service's script crosses that script and the caller's (MD5-5):
/// it is still the framework's, which names the artifact it refused, so it passes the caller's ignore-error and the
/// outer call is that error too, recording nothing, where an application's own Unauthorized would be recorded.
#[test]
fn a_denial_that_crossed_two_scripts_is_still_the_frameworks() {
    let (facade, ctx) = authz_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncok").unwrap();
    let err = super::sync("call#Whoami", &BTreeMap::new()).unwrap_err();
    assert_eq!(err.kind(), crate::context::ErrorKind::Unauthorized, "{err}");
    let denied = err.denied().expect("the refused artifact, carried across both scripts");
    assert_eq!(denied.artifact_type, "AT_ENTITY", "{denied:?}");
    assert_eq!(denied.name, "moqui.test.TestEntity", "{denied:?}");
    assert!(ctx.message().errors().is_empty(), "{:?}", ctx.message().errors());
    crate::user::logout().unwrap();
    let _authz = ctx.disable_authz();
    assert_eq!(medium(&facade, "NESTED"), None);
}

/// As Java's `validateCall`, input that fails validation is an error in the caller's message facade, and nothing runs.
#[test]
fn an_async_call_with_invalid_input_reports_it_when_queued() {
    let (facade, ctx) = authz_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncok").unwrap();
    let mut params = whoami("BADINPUT");
    params.insert("count".into(), Value::string("not a number"));
    super::async_call("authz#Whoami", &params).unwrap();
    assert!(!ctx.message().errors().is_empty(), "no validation error at queue time");
    assert_eq!(ctx.factory().service_pools().pending(), 0);
    ctx.message().clear();
    let mut future = super::start_future("authz#Whoami", &params).unwrap();
    assert_eq!(future.get(None).unwrap(), Some(BTreeMap::new()));
    assert!(!ctx.message().errors().is_empty(), "no validation error for the future");
    ctx.message().clear();
    crate::user::logout().unwrap();
    assert_eq!(ctx.factory().run_pending(), 0);
    let _authz = ctx.disable_authz();
    assert_eq!(medium(&facade, "BADINPUT"), None);
}

/// As Java's `ServiceCallAsyncImpl`, an async call in a sim session is skipped: a worker would not run in the sim.
#[test]
fn an_async_call_in_a_sim_session_is_skipped() {
    let (facade, ctx) = inline_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    facade.set_sim_active(true);
    super::async_call("inline#Mark", &mark("SIM1", "none")).unwrap();
    assert_eq!(ctx.factory().service_pools().pending(), 0);
    let out = super::call_future("inline#Echo", &BTreeMap::new()).unwrap();
    assert_eq!(out.get("simSkipped"), Some(&Value::Bool(true)));
    assert_eq!(out.get("serviceName").and_then(Value::as_str), Some("inline#Echo"));
    facade.set_sim_active(false);
    assert_eq!(ctx.factory().run_pending(), 0);
    assert_eq!(medium(&facade, "SIM1"), None);
}

/// A call registered for the commit is checked where it is registered, as an async call made there: `asyncinherit` may
/// not run `authz#Whoami` itself, but `authz#Register` passes its authorization down. The transaction is the caller's and
/// commits after `authz#Register` is off the stack, as a screen transition commits after its screens are popped, and the
/// call still runs then, as that user.
#[test]
fn a_call_registered_for_the_commit_keeps_the_authorization_it_was_registered_with() {
    let (facade, ctx) = authz_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncinherit").unwrap();
    let tx = facade.transactions_for("moqui.test.TestEntity").unwrap();
    assert!(tx.begin(None).unwrap());
    super::sync("authz#Register", &whoami("REG1")).unwrap();
    assert!(ctx.message().errors().is_empty(), "{:?}", ctx.message().errors());
    assert_eq!(ctx.factory().service_pools().pending(), 0, "queued before the commit");
    tx.commit().unwrap();
    crate::user::logout().unwrap();
    assert_eq!(ctx.factory().run_pending(), 1);
    let _authz = ctx.disable_authz();
    assert_eq!(medium(&facade, "REG1").as_deref(), Some("asyncinherit/asyncinherit"));
}

/// Registered where nothing authorizes it, the call is refused at once and nothing runs after the commit.
#[test]
fn a_call_registered_for_the_commit_where_it_is_not_authorized_is_refused() {
    let (facade, ctx) = authz_context();
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncinherit").unwrap();
    let tx = facade.transactions_for("moqui.test.TestEntity").unwrap();
    assert!(tx.begin(None).unwrap());
    let err = super::register_on_end("authz#Whoami", &whoami("REG2"), super::OnEnd::Commit).unwrap_err();
    assert_eq!(
        crate::context::ErrorKind::of(&err),
        crate::context::ErrorKind::Unauthorized,
        "{err}"
    );
    tx.commit().unwrap();
    crate::user::logout().unwrap();
    assert_eq!(ctx.factory().run_pending(), 0);
    let _authz = ctx.disable_authz();
    assert_eq!(medium(&facade, "REG2"), None);
}

/// The tx-commit rules of a call run after the commit under the authorization the call had, as its inline rules do:
/// the rule of `authz#Register` may call `authz#Whoami` for `asyncinherit`. The rule of `open#Register`, which needs no
/// authorization and passes none down, may not, as it could not inline.
#[test]
fn tx_commit_rules_run_under_the_authorization_of_their_call() {
    let (facade, ctx) = authz_context();
    super::eca_rules::install(
        ctx.factory(),
        super::eca_rules::from_xml(
            r#"<secas>
                <seca service="authz#Register" when="tx-commit">
                    <actions><service-call name="authz#Whoami" in-map="{id: 'RULE-' + id}"/></actions>
                </seca>
                <seca service="open#Register" when="tx-commit">
                    <actions><service-call name="authz#Whoami" in-map="{id: 'RULE-' + id}"/></actions>
                </seca>
            </secas>"#,
            "",
        ),
    );
    let _entered = ctx.enter();
    crate::user::internal_login_user("asyncinherit").unwrap();
    for (service, id) in [("authz#Register", "IN"), ("open#Register", "OPEN")] {
        let tx = facade.transactions_for("moqui.test.TestEntity").unwrap();
        assert!(tx.begin(None).unwrap());
        super::sync(service, &whoami(id)).unwrap();
        tx.commit().unwrap();
        ctx.message().clear();
    }
    crate::user::logout().unwrap();
    ctx.factory().run_pending();
    let _authz = ctx.disable_authz();
    let ran = medium(&facade, "RULE-IN").unwrap_or_default();
    assert!(ran.starts_with("asyncinherit/"), "{ran}");
    assert_eq!(medium(&facade, "RULE-OPEN"), None);
}

/// A bare name read often in a script is bound on the global object (plans/archive/Profiling3.md S2): what the script
/// writes to it is on the stack after the run and when `context` reads it meanwhile, a service the script calls does
/// not see it (its own context), the binding has its value again after the call, and `delete context.name` unbinds it.
#[test]
fn a_bound_name_writes_back_and_stays_out_of_a_nested_run() {
    let (_facade, ctx) = inline_context();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    crate::script::set_context_name("extra", Value::I64(0)).unwrap();
    crate::script::run_script(
        r#"for (let i = 0; i < 10; i++) extra = extra + 1;
        viaContext = context.extra;
        seenByService = ec.service.sync().name("inline#Undeclared").call().seen;
        afterCall = extra;
        extra = extra + 5;"#,
    )
    .unwrap();
    for check in [
        "extra == 15",
        "viaContext == 10",
        "seenByService == null",
        "afterCall == 10",
    ] {
        assert!(crate::script::eval_condition(check).unwrap(), "{check}");
    }
    crate::script::run_script(
        r#"for (let i = 0; i < 10; i++) extra = extra + 1;
        delete context.extra;
        gone = context.extra == null && extra == null && !context.containsKey('extra');"#,
    )
    .unwrap();
    // a missing name reads as null, as in Groovy
    assert!(crate::script::eval_condition("gone === true").unwrap());
    crate::script::clear_context_stack();
}
