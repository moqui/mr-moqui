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

//! The harness on the in-memory database: what a spec file can say, and what a run reports.

use std::sync::{Arc, Mutex};

use super::run::{
    run_on_thread, run_script_on_thread, run_spec, CaseExtras, Outcome, RunOptions, ScriptFile, ScriptThread, SpecFile,
    SpecHost, SpecResult,
};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};

fn run(source: &str) -> SpecResult {
    run_with(source, &RunOptions::default())
}

fn run_with(source: &str, options: &RunOptions) -> SpecResult {
    run_in(&ExecutionContextFactory::test_context(), source, options)
}

fn run_in(context: &ExecutionContext, source: &str, options: &RunOptions) -> SpecResult {
    moqui_core::script::clear_context_stack();
    context.factory().set_entity(moqui_core::testing::open());
    let _entered = context.enter();
    let spec = SpecFile {
        name: "Sample".to_string(),
        display: "test/Sample.spec.js".to_string(),
        source: source.to_string(),
    };
    run_spec(&spec, options, &mut |_| {})
}

fn outcomes(result: &SpecResult) -> Vec<(String, &'static str)> {
    result
        .cases
        .iter()
        .map(|case| {
            let kind = match &case.outcome {
                Outcome::Passed => "passed",
                Outcome::Failed(_) => "failed",
                Outcome::Ignored(_) => "ignored",
                Outcome::Skipped(_) => "skipped",
            };
            (case.name.clone(), kind)
        })
        .collect()
}

fn failure(result: &SpecResult, index: usize) -> &super::run::Failure {
    match &result.cases[index].outcome {
        Outcome::Failed(failure) => failure,
        other => panic!("case {index} did not fail: {other:?}"),
    }
}

#[test]
fn features_share_file_state_and_pass_values_from_when_to_then() {
    let result = run(r#"
let shared = 0
const order = []
spec({
    setupSpec() { order.push("setupSpec") },
    setup() { order.push("setup") },
    cleanup() { order.push("cleanup") },
    cleanupSpec() { if (order.join() !== "setupSpec,setup,cleanup,setup,cleanup") throw new Error(order.join()) },
})
feature("first", {
    when() { shared = 2; return { total: toDecimal("16.990"), list: [1, toDecimal("2.0")] } },
    then({ total, list }) {
        total == 16.99
        total > 10
        shared == 2
        list == [1, 2]
        list != []
        !""
    },
})
feature("second", {
    given() { return { a: 1 } },
    expect: ({ a }) => a + shared == "3",
})
"#);
    assert!(result.setup_failure.is_none(), "{:?}", result.setup_failure);
    assert!(result.cleanup_failure.is_none(), "{:?}", result.cleanup_failure);
    assert_eq!(
        outcomes(&result),
        vec![("first".to_string(), "passed"), ("second".to_string(), "passed")]
    );
}

/// A spec's registration, setupSpec, features and cleanupSpec are runs of their own: an upload and a stream setupSpec
/// made, kept in the file's variables, still read in a feature and in cleanupSpec (the runtime lets such objects go
/// when the spec ends, not at the end of each run).
#[test]
fn objects_setup_spec_made_last_until_the_spec_ends() {
    let result = run(r#"
let upload = null
let stream = null
spec({
    setupSpec() { upload = __moquiTestHost.uploadedFile("a.txt", "hello"); stream = upload.getInputStream() },
    cleanupSpec() { if (upload.getString() !== "hello") throw new Error("the upload went before the spec ended") },
})
feature("reads what setupSpec made", {
    expect: () => upload.getName() == "a.txt" && stream.getText() == "hello",
})
"#);
    assert!(result.setup_failure.is_none(), "{:?}", result.setup_failure);
    assert!(result.cleanup_failure.is_none(), "{:?}", result.cleanup_failure);
    assert_eq!(
        outcomes(&result),
        vec![("reads what setupSpec made".to_string(), "passed")],
        "{:?}",
        result.cases.first().map(|case| &case.outcome)
    );
}

#[test]
fn a_false_condition_fails_with_a_diagram_and_its_line() {
    let result = run(r#"spec({})
feature("prices", {
    when() { return { priceMap: { price: toDecimal("16.98"), uom: "USD" } } },
    then({ priceMap }) {
        priceMap.uom == "USD"
        priceMap.price == 16.99
    },
})
"#);
    let failure = failure(&result, 0);
    assert_eq!(failure.kind, "assertion");
    assert_eq!(failure.block, "then");
    assert_eq!(failure.location.as_deref(), Some("test/Sample.spec.js:6"));
    assert_eq!(
        failure.message,
        "Condition not satisfied:\n\npriceMap.price == 16.99\n|        |     |\n|        16.98 false\n{\"price\":\"16.98\",\"uom\":\"USD\"}"
    );
}

#[test]
fn groovy_truth_and_void_calls() {
    let result = run(r#"
feature("empty list is false", { expect() { !list }, where: [{ list: [] }] })
feature("void call passes", { expect() { (function () {})() } })
feature("empty list fails", { expect() { [] } })
feature("zero decimal fails", { expect() { toDecimal("0.00") } })
"#);
    assert_eq!(
        outcomes(&result),
        vec![
            ("empty list is false".to_string(), "passed"),
            ("void call passes".to_string(), "passed"),
            ("empty list fails".to_string(), "failed"),
            ("zero decimal fails".to_string(), "failed"),
        ]
    );
}

#[test]
fn logical_operators_give_the_operand_groovy_truth_chooses() {
    let result = run(r#"
let calls = 0
const count = () => { calls++; return calls }
feature("a list or [] as an argument", { expect({ x }) { Array.from(x.checks || []).length == 2 }, where: [{ x: { checks: ["a", "b"] } }] })
feature("a missing list as an argument", { expect({ x }) { Array.from(x.checks || []).length == 0 }, where: [{ x: {} }] })
feature("a comparison side", { expect({ row }) { (row.name || "") == "" }, where: [{ row: { name: null } }] })
feature("an empty list is not chosen", { expect() { ([] || "x") == "x" } })
feature("&& keeps the false operand", { expect() { (0 && "x") === 0 } })
feature("&& gives the right side", { expect() { ("a" && "b") == "b" } })
feature("&& keeps an empty list, where JavaScript gives the right side", { expect() { Array.isArray([] && "x") && ([] && "x").length === 0 } })
feature("each side once, the right only when chosen", { expect() { (count() || count()) == 1 && calls == 1 } })
feature("a false && fails", { expect() { "a" && [] } })
feature("a false || fails", { expect() { null || 0 } })
"#);
    assert_eq!(
        outcomes(&result),
        vec![
            ("a list or [] as an argument".to_string(), "passed"),
            ("a missing list as an argument".to_string(), "passed"),
            ("a comparison side".to_string(), "passed"),
            ("an empty list is not chosen".to_string(), "passed"),
            ("&& keeps the false operand".to_string(), "passed"),
            ("&& gives the right side".to_string(), "passed"),
            (
                "&& keeps an empty list, where JavaScript gives the right side".to_string(),
                "passed"
            ),
            ("each side once, the right only when chosen".to_string(), "passed"),
            ("a false && fails".to_string(), "failed"),
            ("a false || fails".to_string(), "failed"),
        ]
    );
}

#[test]
fn assert_checks_a_condition_in_a_loop() {
    let result =
        run("feature('loop', {\n  expect() {\n    for (const n of [1, 2, 3]) assert(n < 3, `n is ${n}`)\n  },\n})\n");
    let failure = failure(&result, 0);
    assert_eq!(failure.kind, "assertion");
    assert_eq!(failure.message, "Assertion failed: n is 3\n\nvalue: false");
    assert_eq!(
        failure.location.as_deref(),
        Some("test/Sample.spec.js:3"),
        "{failure:?}"
    );
}

#[test]
fn an_error_names_the_block_and_the_spec_line() {
    let result = run("feature('throws', {\n  when() {\n    const x = null\n    return { y: x.field }\n  },\n  then({ y }) { y == 1 },\n})\n");
    let failure = failure(&result, 0);
    assert_eq!(failure.kind, "error");
    assert_eq!(failure.block, "when");
    assert_eq!(
        failure.location.as_deref(),
        Some("test/Sample.spec.js:4"),
        "{failure:?}"
    );
    assert!(failure.message.starts_with("TypeError: "), "{}", failure.message);
}

#[test]
fn where_rows_unroll_and_the_filter_picks_features() {
    let source = r#"
feature("row #a plus #b", {
    where: [{ a: 1, b: 2, sum: 3 }, { a: "x", b: 2, sum: 5 }],
    expect: ({ a, b, sum }) => a + b == sum,
})
feature("other", { expect() { true } })
"#;
    let result = run(source);
    assert_eq!(
        outcomes(&result),
        vec![
            ("row 1 plus 2".to_string(), "passed"),
            ("row \"x\" plus 2".to_string(), "failed"),
            ("other".to_string(), "passed"),
        ]
    );
    let filtered = run_with(
        source,
        &RunOptions {
            feature_filter: Some("other".to_string()),
            ..RunOptions::default()
        },
    );
    assert_eq!(outcomes(&filtered), vec![("other".to_string(), "passed")]);
}

#[test]
fn stepwise_skips_after_a_failure_and_ignore_is_reported() {
    let result = run(r#"
spec({ stepwise: true })
feature("a", { ignore: "not yet", expect() { false } })
feature("b", { expect() { 1 == 2 } })
feature("c", { expect() { true } })
"#);
    assert_eq!(
        outcomes(&result),
        vec![
            ("a".to_string(), "ignored"),
            ("b".to_string(), "failed"),
            ("c".to_string(), "skipped")
        ]
    );
}

/// `slow` is not a field: a long test belongs in the acceptance suite, so a spec or feature still marked slow fails when
/// its file loads, naming the field.
#[test]
fn a_slow_field_fails_the_file() {
    for source in [
        "spec({ slow: true })\nfeature(\"a\", { expect() { true } })",
        "feature(\"a\", { slow: true, expect() { true } })",
    ] {
        let result = run(source);
        let failure = result.setup_failure.expect("the file fails to load");
        assert!(failure.message.contains("unknown field slow"), "{}", failure.message);
    }
}

#[test]
fn message_errors_fail_a_feature_unless_allowed() {
    let result = run(r#"
feature("left an error", { expect() { ec.message.addError("left behind") } })
feature("allowed", { allowMessageErrors: true, expect() { ec.message.addError("fine") } })
feature("next starts clean", { expect() { !ec.message.hasError() } })
feature("service failure throws", { when() { call("no.such.Service.do#Nothing", {}) }, then() { true } })
"#);
    assert_eq!(
        outcomes(&result),
        vec![
            ("left an error".to_string(), "failed"),
            ("allowed".to_string(), "passed"),
            ("next starts clean".to_string(), "passed"),
            ("service failure throws".to_string(), "failed"),
        ]
    );
    assert_eq!(failure(&result, 0).kind, "messages");
    assert_eq!(failure(&result, 0).details, vec!["left behind".to_string()]);
    let thrown = failure(&result, 3);
    assert!(
        thrown
            .message
            .starts_with("Error: service no.such.Service.do#Nothing failed"),
        "{}",
        thrown.message
    );
}

#[test]
fn registration_errors_fail_the_spec() {
    let unrewritten = run("const make = () => ({ then() { 1 == 2 }, when() {} })\nfeature('helper built', make())\n");
    let failure = unrewritten.setup_failure.expect("registration failure");
    assert_eq!(failure.kind, "registration");
    assert!(failure.message.contains("was not rewritten"), "{}", failure.message);
    let misspelled = run("feature('typo', { expcet() { true } })\n");
    assert!(misspelled
        .setup_failure
        .expect("registration failure")
        .message
        .contains("unknown field expcet"));
    let syntax = run("feature('bad', { expect() { 1 == } })\n");
    assert!(syntax.setup_failure.expect("syntax").message.contains("line 1"));
}

#[test]
fn setup_spec_failure_skips_the_features_and_cleanup_still_runs() {
    let result = run(r#"
let cleaned = false
spec({ setupSpec() { throw new Error("no fixture") }, cleanupSpec() { cleaned = true; throw new Error("cleaned") } })
feature("a", { expect() { true } })
"#);
    assert!(result.setup_failure.as_ref().unwrap().message.contains("no fixture"));
    assert_eq!(result.cleanup_failure.as_ref().unwrap().message, "Error: cleaned");
    assert_eq!(outcomes(&result), vec![("a".to_string(), "skipped")]);
}

#[test]
fn temp_sequences_effective_time_and_check_data() {
    let result = run(r#"
const effectiveTime = 1265198400000
spec({
    tempSequences: { start: 55500, banks: { "moqui.basic.Enumeration": 10 } },
    setupSpec() { ec.user.setEffectiveTime(effectiveTime) },
    setup() { ec.artifactExecution.disableAuthz() },
    cleanup() { ec.artifactExecution.enableAuthz() },
})
feature("pinned", {
    when() {
        const e = ec.entity.makeValue("moqui.basic.Enumeration")
        e.enumTypeId = "T1"; e.description = "one"
        e.setSequencedIdPrimary(); e.create()
        const errs = checkData(`<entity-facade-xml>
            <moqui.basic.Enumeration enumId="55500" enumTypeId="T1" description="one"/></entity-facade-xml>`)
        const bad = checkData(`<entity-facade-xml>
            <moqui.basic.Enumeration enumId="55500" description="two"/></entity-facade-xml>`)
        return { id: e.enumId, errs, bad, now: ec.user.nowTimestamp }
    },
    then({ id, errs, bad, now }) {
        id == "55500"
        errs.length == 0
        bad.length == 1
        now == effectiveTime
    },
})
"#);
    assert!(result.setup_failure.is_none(), "{:?}", result.setup_failure);
    assert_eq!(
        outcomes(&result),
        vec![("pinned".to_string(), "passed")],
        "{:?}",
        result.cases
    );
}

#[test]
fn data_check_messages_are_in_a_failure() {
    let result = run(r#"
feature("check", {
    when() { return { errs: checkData(`<entity-facade-xml><moqui.basic.Enumeration enumId="NOPE"/></entity-facade-xml>`) } },
    then({ errs }) { errs.length == 0 },
})
"#);
    let failure = failure(&result, 0);
    assert_eq!(
        failure.details,
        vec!["data check: Entity moqui.basic.Enumeration record not found for primary key {enumId=NOPE}".to_string()]
    );
}

#[test]
fn parallel_runs_a_function_on_threads_with_their_own_contexts() {
    let result = run(r#"
feature("threads", {
    when() {
        return { out: parallel(3, (n, args) => ({ n, base: args.base, user: ec.user.username }), { base: 10 }, { transaction: false }) }
    },
    then({ out }) {
        out.length == 3
        out.map(o => o.n + o.base).join() == "10,11,12"
        out[0].user == null
    },
})
feature("a failing thread fails the feature", {
    expect() { parallel(2, (n) => { if (n === 1) throw new Error("thread one") }, null, { transaction: false }) },
})
"#);
    assert_eq!(
        outcomes(&result),
        vec![
            ("threads".to_string(), "passed"),
            ("a failing thread fails the feature".to_string(), "failed"),
        ],
        "{:?}",
        result.cases
    );
    assert!(
        failure(&result, 1).message.contains("thread 1: Error: thread one"),
        "{}",
        failure(&result, 1).message
    );
}

/// A regex literal, a string or a template with non-ASCII text in a `then` block runs, and a failing one draws its
/// diagram under the right characters.
#[test]
fn unicode_in_conditions_runs_and_draws_its_diagram() {
    let result = run(r#"
feature("unicode passes", {
    when() { return { label: "Today · 3 — é", n: 2 } },
    then({ label, n }) {
        label.length == 13
        /^Today · \d+ — é$/.test(label)
        label.match(/[·•]/u) != null
        `· ${n} ·` == "· 2 ·"
        'é·' + n == "é·2"
    },
})
feature("unicode fails", {
    when() { return { label: "Today · 3" } },
    then({ label }) {
        /^Tomorrow · \d+$/.test(label) || label == "é·"
    },
})
"#);
    assert_eq!(
        outcomes(&result),
        vec![
            ("unicode passes".to_string(), "passed"),
            ("unicode fails".to_string(), "failed")
        ],
        "{:?}",
        result.cases
    );
    let failure = failure(&result, 1);
    assert_eq!(failure.kind, "assertion", "{failure:?}");
    let lines: Vec<&str> = failure.message.lines().collect();
    assert_eq!(lines[2], r#"/^Tomorrow · \d+$/.test(label) || label == "é·""#);
    // The bar under `label ==` is under its `==`, counted in characters, not UTF-8 bytes.
    let bars: Vec<char> = lines[3].chars().collect();
    let column = |needle: &str| lines[2][..lines[2].find(needle).unwrap()].chars().count();
    assert_eq!(bars.get(column("==")), Some(&'|'), "{}", failure.message);
    assert_eq!(bars.get(column("test")), Some(&'|'), "{}", failure.message);
}

#[test]
fn skip_in_a_feature_and_in_setup_spec_reports_skipped() {
    let result = run(r#"
feature("skipped here", { expect() { skip("no fixture user"); false } })
feature("runs", { expect() { true } })
"#);
    assert_eq!(
        outcomes(&result),
        vec![("skipped here".to_string(), "skipped"), ("runs".to_string(), "passed")]
    );
    assert_eq!(result.cases[0].outcome, Outcome::Skipped("no fixture user".to_string()));
    let whole = run(r#"
let cleaned = false
spec({ setupSpec() { skip("the server has no fixtures") }, cleanupSpec() { cleaned = true } })
feature("a", { expect() { false } })
feature("b", { expect() { false } })
"#);
    assert!(whole.setup_failure.is_none(), "{:?}", whole.setup_failure);
    assert!(!whole.failed());
    assert_eq!(
        whole.cases.iter().map(|case| case.outcome.clone()).collect::<Vec<_>>(),
        vec![Outcome::Skipped("the server has no fixtures".to_string()); 2]
    );
}

/// A client host for the tests: `echo` answers its arguments, `problem` records a page problem for the case, and a
/// failed case gets an attachment.
#[derive(Default)]
struct FakeHost {
    calls: Mutex<Vec<String>>,
    problems: Mutex<Vec<String>>,
    specs_closed: Mutex<u32>,
}

const FAKE_PRELUDE: &str = r#"(function (g) {
    const define = (name, value) => Object.defineProperty(g, name, { value, writable: true, configurable: true });
    const host = (name, args) => JSON.parse(__moquiTestHost.call(name, JSON.stringify(args)));
    Object.defineProperty(g, "ec", { get() { throw new Error("`ec` is the server's: a client test runs outside it") }, configurable: true });
    define("call", () => { throw new Error("call() is the server's: use http") });
    define("echo", (value) => host("echo", value));
    define("problem", (text) => host("problem", text));
    define("fail", () => host("fail", null));
})(globalThis);"#;

impl SpecHost for FakeHost {
    fn prelude(&self) -> &str {
        FAKE_PRELUDE
    }

    fn call(&self, name: &str, args: &str) -> Result<String, String> {
        self.calls.lock().unwrap().push(format!("{name} {args}"));
        match name {
            "echo" => Ok(format!(
                "{{\"echoed\":{args},\"context\":{}}}",
                ExecutionContext::with_current(|_| ()).is_some()
            )),
            "problem" => {
                self.problems.lock().unwrap().push(args.trim_matches('"').to_string());
                Ok("null".to_string())
            }
            other => Err(format!("{other}: the host refused")),
        }
    }

    fn after_case(&self, _case: &str, failed: bool, _allow_problems: bool) -> CaseExtras {
        CaseExtras {
            problems: std::mem::take(&mut *self.problems.lock().unwrap()),
            attachments: if failed {
                vec!["out/failed-1.png".to_string()]
            } else {
                Vec::new()
            },
            output: String::new(),
        }
    }

    fn after_spec(&self) {
        *self.specs_closed.lock().unwrap() += 1;
    }
}

fn run_client(source: &str) -> (SpecResult, Arc<FakeHost>) {
    moqui_core::script::clear_context_stack();
    assert!(
        ExecutionContext::with_current(|_| ()).is_none(),
        "no context is entered"
    );
    let host = Arc::new(FakeHost::default());
    let spec = SpecFile {
        name: "Client".to_string(),
        display: "test/client/Client.spec.js".to_string(),
        source: source.to_string(),
    };
    let options = RunOptions {
        host: Some(host.clone()),
        ..RunOptions::default()
    };
    let result = run_spec(&spec, &options, &mut |_| {});
    (result, host)
}

#[test]
fn a_client_spec_runs_under_its_host_with_no_execution_context() {
    let (result, host) = run_client(
        r#"
let seen
spec({ setupSpec() { seen = echo({ n: 1 }) } })
feature("host calls answer JSON", {
    when() { return { out: echo(["a", 2]) } },
    then({ out }) {
        out.echoed == ["a", 2]
        out.context == false
        seen.echoed.n == 1
        dec("1.50") == 1.5
        sum([{ v: 1 }, { v: "2.5" }], "v") == 3.5
    },
})
feature("ec names the client equivalent", { expect() { ec.user.username == null } })
feature("call names the client equivalent", { expect() { call("x.y#z", {}) } })
feature("a host error is the script's", { expect() { fail() } })
feature("a page problem fails a passing case", { when() { problem("console error: boom") }, then() { true } })
feature("an allowed page problem passes", { allowPageProblems: true, when() { problem("console error: fine") }, then() { true } })
feature("skip in a client spec", { expect() { skip("not on this server") } })
"#,
    );
    assert!(result.setup_failure.is_none(), "{:?}", result.setup_failure);
    assert_eq!(
        outcomes(&result),
        vec![
            ("host calls answer JSON".to_string(), "passed"),
            ("ec names the client equivalent".to_string(), "failed"),
            ("call names the client equivalent".to_string(), "failed"),
            ("a host error is the script's".to_string(), "failed"),
            ("a page problem fails a passing case".to_string(), "failed"),
            ("an allowed page problem passes".to_string(), "passed"),
            ("skip in a client spec".to_string(), "skipped"),
        ],
        "{:?}",
        result.cases
    );
    let ec_failure = failure(&result, 1);
    assert!(
        ec_failure
            .message
            .contains("`ec` is the server's: a client test runs outside it"),
        "{}",
        ec_failure.message
    );
    assert_eq!(ec_failure.location.as_deref(), Some("test/client/Client.spec.js:14"));
    assert!(failure(&result, 2).message.contains("call() is the server's: use http"));
    let refused = failure(&result, 3);
    assert_eq!(refused.message, "Error: fail: the host refused");
    assert_eq!(refused.attachments, vec!["out/failed-1.png".to_string()]);
    let problems = failure(&result, 4);
    assert_eq!(problems.kind, "problems");
    assert_eq!(problems.details, vec!["console error: boom".to_string()]);
    assert_eq!(*host.specs_closed.lock().unwrap(), 1);
    assert!(
        host.calls.lock().unwrap()[0].starts_with("echo {\"n\":1}"),
        "{:?}",
        host.calls
    );
}

#[test]
fn skip_in_a_client_setup_spec_skips_the_spec_and_a_load_failure_still_closes_it() {
    let (result, host) =
        run_client("spec({ setupSpec() { skip('no fixtures') } })\nfeature('a', { expect() { false } })\n");
    assert!(!result.failed());
    assert_eq!(result.cases[0].outcome, Outcome::Skipped("no fixtures".to_string()));
    assert_eq!(*host.specs_closed.lock().unwrap(), 1);
    let (broken, host) = run_client("feature('bad', { expect() { 1 == } })\n");
    assert_eq!(broken.setup_failure.expect("syntax").kind, "registration");
    assert_eq!(*host.specs_closed.lock().unwrap(), 1);
}

#[test]
fn run_on_thread_calls_a_function_in_its_own_engine_with_the_host() {
    let host: Arc<dyn SpecHost> = Arc::new(FakeHost::default());
    let handle = run_on_thread(
        Arc::clone(&host),
        "moqui-test-thread",
        "(user, args) => ({ user, sum: args.a + args.b, echoed: echo(user).echoed, hasEc: (() => { try { return !!ec.user } catch (e) { return e.message } })() })",
        "[3, {\"a\": 1, \"b\": 2}]",
    )
    .unwrap();
    let out: serde_json::Value = serde_json::from_str(&handle.join().unwrap().unwrap()).unwrap();
    assert_eq!(out["user"], 3);
    assert_eq!(out["sum"], 3);
    assert_eq!(out["echoed"], 3);
    assert_eq!(out["hasEc"], "`ec` is the server's: a client test runs outside it");
    let failed = run_on_thread(
        host,
        "moqui-test-thread",
        "() => { throw new Error('in the thread') }",
        "[]",
    )
    .unwrap()
    .join()
    .unwrap();
    assert!(failed.unwrap_err().contains("in the thread"));
}

#[test]
fn run_script_on_thread_evaluates_a_file_then_calls_a_function() {
    let fake = Arc::new(FakeHost::default());
    let host: Arc<dyn SpecHost> = fake.clone();
    let file = |source: &str| {
        Some(ScriptFile {
            display: "test/load/Thread.load.js".to_string(),
            source: source.to_string(),
        })
    };
    // what the file registers keeps the file's top-level names
    let handle = run_script_on_thread(
        Arc::clone(&host),
        ScriptThread {
            name: "moqui-test-script".to_string(),
            // a plain set of a global is the context stack's data, so the state is defined
            before: "Object.defineProperty(globalThis, 'registered', { value: {}, configurable: true }); \
                     Object.defineProperty(globalThis, 'given', { value: 5, configurable: true })"
                .to_string(),
            file: file("const helper = (n) => n * given\nregistered.run = (n) => helper(n) + echo(1).echoed"),
            call: "(n) => ({ out: registered.run(n) })".to_string(),
            args_json: "[2]".to_string(),
            after: String::new(),
            around: Some(Box::new(|body| body().map(|json| format!("{{\"wrapped\":{json}}}")))),
        },
    )
    .unwrap();
    let out: serde_json::Value = serde_json::from_str(&handle.join().unwrap().unwrap()).unwrap();
    assert_eq!(out["wrapped"]["out"], 11);
    // an error in the file names it and its line
    let failed = run_script_on_thread(
        host,
        ScriptThread {
            name: "moqui-test-script".to_string(),
            file: file("const ok = 1\nthrow new Error('in the file')"),
            call: "() => 1".to_string(),
            args_json: "[]".to_string(),
            // still evaluated after the file threw
            after: "echo('after')".to_string(),
            ..ScriptThread::default()
        },
    )
    .unwrap()
    .join()
    .unwrap()
    .unwrap_err();
    assert!(failed.contains("in the file"), "{failed}");
    assert!(failed.contains("Thread.load.js"), "{failed}");
    assert!(fake.calls.lock().unwrap().iter().any(|call| call == "echo \"after\""));
}

#[test]
fn assert_methods_pass_and_a_failure_shows_both_values() {
    let passed = run(r#"
feature("methods", {
    expect() {
        assert.equal(1, 1)
        assert.equal(NaN, NaN)
        assert.notEqual(1, 2)
        assert.notEqual(0, -0)
        assert.ok("x")
        assert.deepEqual({ a: [1, { b: "x" }], c: undefined }, { a: [1, { b: "x" }], c: undefined })
        assert.deepEqual(new Date(5), new Date(5))
        assert.deepEqual(/a/i, /a/i)
        const left = {}; left.self = left
        const right = {}; right.self = right
        assert.deepEqual(left, right)
        const shared = [1, 2]
        assert.deepEqual({ a: shared, b: shared }, { a: [1, 2], b: [1, 2] })
        assert.deepEqual([shared, shared], [[1, 2], [1, 2]])
        assert.match("abc", /b/)
        assert.doesNotMatch("abc", /z/)
        assert.throws(() => { throw new Error("nope 12") }, /nope/)
        assert.throws(() => { throw new TypeError("t") }, TypeError)
        assert.rejects(() => Promise.reject(new Error("later")), /later/)
        assert.rejects(async () => { throw new Error("async later") }, /async later/)
    },
})
"#);
    assert!(passed.setup_failure.is_none(), "{:?}", passed.setup_failure);
    assert_eq!(outcomes(&passed), vec![("methods".to_string(), "passed")]);

    let unequal = run("feature('equal', { expect() { assert.equal(1, 2, 'count') } })");
    let unequal_failure = failure(&unequal, 0);
    assert_eq!(unequal_failure.kind, "assertion");
    assert_eq!(
        unequal_failure.message,
        "Assertion failed: assert.equal\n\nactual:   1\nexpected: 2\n\ncount"
    );

    let shallow = run("feature('deep', { expect() { assert.deepEqual({ a: undefined }, {}) } })");
    let shallow_failure = failure(&shallow, 0);
    assert_eq!(shallow_failure.kind, "assertion");
    assert!(
        shallow_failure.message.contains("assert.deepEqual") && shallow_failure.message.contains("undefined"),
        "{}",
        shallow_failure.message
    );

    let shared = run("feature('shared', { expect() { const one = [1]; assert.deepEqual([one, one], [[1], [2]]) } })");
    assert_eq!(failure(&shared, 0).kind, "assertion");

    let pending = run("feature('pending', { expect() { assert.rejects(() => new Promise(() => {})) } })");
    let pending_failure = failure(&pending, 0);
    assert_eq!(pending_failure.kind, "assertion");
    assert!(
        pending_failure.message.contains("still pending"),
        "{}",
        pending_failure.message
    );
}

#[test]
fn run_in_context_calls_back_into_the_sandbox() {
    let result = run(r#"
feature("dialog sandbox", {
    expect() {
        let html = ""
        const context = {
            sri: { write: (text) => { html += text } },
            ec: { resource: { expand: (text) => text } },
            items: new Set(),
            box: { n: 0, add(x) { this.n += x; return this } }
        }
        const source = `(function () { "use strict";
            const w = (text) => sri.write(text);
            w("hi");
            items.add("a");
            box.add(1).add(2);
            const h = { containerDialog(node) { sri.write(node.attrs.id); return h } };
            Object.defineProperty(globalThis, "$mqHtml", { value: h, configurable: true });
            return StringUtilities != null;
        })()`
        const sawHelper = runInContext(source, context)
        context.$mqHtml.containerDialog({ attrs: { id: "D" } })
        assert.equal(html, "hiD")
        assert.equal(context.box.n, 3)
        assert.ok(context.items.has("a"))
        assert.equal(sawHelper, true)
    },
})
feature("assignments and completion values", {
    expect() {
        const box = { count: 1, other: 1, held: 1, flag: true, __moquiOut: "kept" }
        // a bare assignment and a var bind the sandbox's names; a write through globalThis is the sandbox's own
        runInContext("count = 2; var other = 5; globalThis.held = 3", box)
        assert.equal(box.count, 2)
        assert.equal(box.other, 5)
        assert.equal(box.held, 3)
        // a second run on the same sandbox defines more and keeps the first's
        runInContext("Object.defineProperty(globalThis, 'made', { value: 1, enumerable: true, configurable: true })", box)
        assert.equal(box.made, 1)
        assert.equal(box.count, 2)
        // the completion value is eval's, also of a statement that is not an expression
        assert.equal(runInContext("flag ? 'x' : 'y'", box), "x")
        assert.equal(runInContext("if (flag) { 'a' } else { 'b' }", box), "a")
        assert.equal(runInContext("try { 'tried' } finally { 'not this' }", box), "tried")
        assert.equal(runInContext("let n = 0; for (const i of [1, 2, 3]) { n += i } n", box), 6)
        assert.equal(runInContext("1; if (false) { 'never' }", box), undefined)
        assert.equal(runInContext("var x = 1; { 'block' }", box), "block")
        // a name the harness uses for itself is the sandbox's still
        assert.equal(box.__moquiOut, "kept")
        // a return outside a function is a syntax error, as eval's
        assert.throws(() => runInContext("return 1", box), SyntaxError)
        // what the source assigned before it threw is kept
        assert.throws(() => runInContext("count = 9; throw new Error('stop')", box), /stop/)
        assert.equal(box.count, 9)
    },
})
"#);
    assert!(result.setup_failure.is_none(), "{:?}", result.setup_failure);
    assert_eq!(
        outcomes(&result),
        vec![
            ("dialog sandbox".to_string(), "passed"),
            ("assignments and completion values".to_string(), "passed")
        ]
    );
}

#[test]
fn a_database_free_spec_masks_entity_call_and_screen_test() {
    let result = run(r#"
spec({ database: false })
feature("masked", {
    expect() {
        assert.throws(() => ec.entity.find("moqui.test.TestEntity"), /database: false/)
        assert.throws(() => call("no.such.service"), /database: false/)
        assert.throws(() => screenTest("/"), /database: false/)
        assert.throws(() => agentTool("/", "a_tool"), /database: false/)
        let resourceError = ""
        try { ec.resource.getLocationText("component://no-such/nope.txt") }
        catch (e) { resourceError = String(e && e.message ? e.message : e) }
        assert.ok(resourceError)
        assert.doesNotMatch(resourceError, /database: false/)
    },
})
"#);
    assert!(result.setup_failure.is_none(), "{:?}", result.setup_failure);
    assert_eq!(outcomes(&result), vec![("masked".to_string(), "passed")], "{result:?}");
}

/// The mask is that spec's. The next spec on this thread sees `ec.entity` again.
#[test]
fn a_database_free_spec_does_not_mask_the_next_spec() {
    let masked = run(r#"
spec({ database: false })
feature("masked", {
    expect() {
        assert.throws(() => ec.entity.find("moqui.test.TestEntity"), /database: false/)
    },
})
"#);
    assert!(masked.setup_failure.is_none(), "{:?}", masked.setup_failure);
    assert_eq!(outcomes(&masked), vec![("masked".to_string(), "passed")], "{masked:?}");
    let result = run(r#"
spec({})
feature("entity is back", {
    expect() {
        assert.equal(typeof ec.entity.find("moqui.test.TestEntity").count(), "number")
    },
})
"#);
    assert!(result.setup_failure.is_none(), "{:?}", result.setup_failure);
    assert_eq!(
        outcomes(&result),
        vec![("entity is back".to_string(), "passed")],
        "{result:?}"
    );
}

/// The screen-template specs read module text through `ec.resource` and never open an entity facade.
#[test]
fn template_specs_run_with_no_entity_facade() {
    let runtime = std::env::temp_dir().join(format!("moqui-template-specs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&runtime);
    std::fs::create_dir_all(&runtime).unwrap();
    let framework =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let _lock = moqui_core::user::session::cookie_property_lock();
    let factory = ExecutionContextFactory::boot_with_options(
        &runtime,
        &framework,
        moqui_core::context::BootOptions {
            executor: moqui_core::context::Executor::Inline,
            test_confs: true,
            ..moqui_core::context::BootOptions::default()
        },
    )
    .expect("boot");
    assert!(
        factory.entity().is_none(),
        "the template specs boot with no entity facade"
    );
    let context = factory.new_context();
    let _entered = context.enter();
    for (name, count) in [
        ("ScreenHtml", 16),
        ("ScreenQvt", 19),
        ("DatePeriod", 8),
        ("FieldTitle", 6),
    ] {
        let path = framework.join(format!("test/{name}.spec.js"));
        let source = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {path:?}: {err}"));
        let spec = SpecFile {
            name: name.to_string(),
            display: format!("framework/test/{name}.spec.js"),
            source,
        };
        let result = run_spec(&spec, &RunOptions::default(), &mut |_| {});
        if let Some(failure) = &result.setup_failure {
            panic!("{name} setup: {}\n{}", failure.message, failure.stack);
        }
        assert_eq!(
            result.cases.len(),
            count,
            "{name} registered {}: {:?}",
            result.cases.len(),
            result.cases.iter().map(|case| case.name.as_str()).collect::<Vec<_>>()
        );
        for case in &result.cases {
            if let Outcome::Failed(failure) = &case.outcome {
                panic!(
                    "{name} / {} failed ({})\n{}\n{}",
                    case.name, failure.kind, failure.message, failure.stack
                );
            }
            assert!(
                matches!(case.outcome, Outcome::Passed),
                "{name} / {} is {:?}",
                case.name,
                case.outcome
            );
        }
    }
    drop(_entered);
    drop(context);
    drop(factory);
    drop(_lock);
    let _ = std::fs::remove_dir_all(&runtime);
}

#[test]
fn set_property_and_with_property_are_put_back_when_the_spec_ends() {
    let (held, block, unfinished) = (
        "testkit_held_property",
        "testkit_block_property",
        "testkit_unfinished_property",
    );
    moqui_lib::env::set_property(block, "before".to_string());
    let result = run(r#"
const read = (name) => System.getProperty(name)
spec({
    cleanupSpec() { if (read("testkit_held_property") !== "on") throw new Error("held through the spec") },
})
feature("setProperty holds for the rest of the spec", {
    when() { setProperty("testkit_held_property", "on"); return {} },
    then() { read("testkit_held_property") == "on" },
})
feature("withProperty holds only in its function, also when it sets the same one again", {
    when() {
        const inside = withProperty("testkit_block_property", "inner", () => {
            setProperty("testkit_block_property", "again")
            return read("testkit_block_property")
        })
        return {inside, after: read("testkit_block_property")}
    },
    then({inside, after}) {
        inside == "again"
        after == "before"
    },
})
"#);
    assert_eq!(
        outcomes(&result).iter().filter(|(_, k)| *k == "passed").count(),
        2,
        "{:?}",
        outcomes(&result)
    );
    assert!(result.setup_failure.is_none() && result.cleanup_failure.is_none());
    assert_eq!(moqui_lib::env::get_property(held), None, "put back after cleanupSpec");
    assert_eq!(moqui_lib::env::get_property(block).as_deref(), Some("before"));
    moqui_lib::env::clear_property(block);
    // a file that fails to load after a setProperty never reaches cleanupSpec: the run's finish puts it back
    let result = run(r#"
setProperty("testkit_unfinished_property", "on")
throw new Error("the file fails")
"#);
    assert!(result.setup_failure.is_some());
    assert_eq!(
        moqui_lib::env::get_property(unfinished),
        None,
        "put back by the run's finish"
    );
}

#[test]
fn set_conf_and_with_conf_set_the_running_conf_and_are_put_back_when_the_spec_ends() {
    let result = run(r#"
const read = (selector) => ec.factory.getConfValue(selector)
spec({
    cleanupSpec() { if (read("ssh-server@public-host") !== "held.example") throw new Error("held through the spec") },
})
feature("setConf holds for the rest of the spec", {
    when() { setConf("ssh-server@public-host", "held.example"); return {} },
    then() { read("ssh-server@public-host") == "held.example" },
})
feature("withConf holds only in its function", {
    when() {
        const before = read("ssh-server@sftp-max-file")
        const inside = withConf("ssh-server@sftp-max-file", "1234", () => read("ssh-server@sftp-max-file"))
        return {before, inside, after: read("ssh-server@sftp-max-file")}
    },
    then({before, inside, after}) {
        inside == "1234"
        after == before
    },
})
feature("a secret attribute is null to a script, and a malformed selector throws", {
    when() {
        let thrown = null
        try { read("ssh-server") } catch (e) { thrown = String(e) }
        return {secret: read("entity-facade@crypt-pass"), thrown}
    },
    then({secret, thrown}) {
        secret == null
        thrown.includes("getConfValue")
    },
})
"#);
    assert_eq!(
        outcomes(&result).iter().filter(|(_, k)| *k == "passed").count(),
        3,
        "{:?} {:?}",
        outcomes(&result),
        result
            .cases
            .iter()
            .map(|case| format!("{:?}", case.outcome))
            .collect::<Vec<_>>()
    );
    assert!(result.setup_failure.is_none() && result.cleanup_failure.is_none());
    assert_eq!(
        moqui_lib::env::get_property("moqui_conf__ssh_server__public_host"),
        None,
        "put back after cleanupSpec"
    );
}

#[test]
fn closed_filters_answers_after_its_function_also_when_it_throws() {
    let result = run(r#"
feature("no filter closed", {
    when() {
        let thrown = null
        try { closedFilters(() => { throw new Error("out of it") }) } catch (e) { thrown = String(e) }
        return {none: closedFilters(() => 1), thrown}
    },
    then({none, thrown}) {
        none == []
        thrown.includes("out of it")
    },
})
"#);
    assert_eq!(outcomes(&result)[0].1, "passed", "{:?}", result.cases[0].outcome);
}

#[test]
fn sleep_pauses_the_spec_thread() {
    let result = run(r#"
feature("sleep pauses for its milliseconds", {
    when() {
        const started = Date.now()
        sleep(60)
        const waited = Date.now() - started
        let refused = null
        try { sleep(Infinity) } catch (e) { refused = String(e) }
        return {waited, refused}
    },
    then({waited, refused}) {
        waited >= 50
        refused.includes("finite number")
    },
})
"#);
    assert_eq!(
        outcomes(&result),
        vec![("sleep pauses for its milliseconds".to_string(), "passed")],
        "{result:?}"
    );
}

/// `agentTools` and `agentTool`: the tools of a screen under the webroot, their answer, preview and refusal.
#[test]
fn a_spec_runs_a_screens_tools_for_agents() {
    let dir = std::env::temp_dir().join(format!("moqui-testkit-agent-tools-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("screen/webroot")).unwrap();
    std::fs::write(
        dir.join("screen/webroot.xml"),
        r#"<screen require-authentication="false"><widgets><subscreens-active/></widgets></screen>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("screen/webroot/Board.xml"),
        r#"<screen require-authentication="false"><parameter name="boardId"/><agent-skill>Draw.</agent-skill>
            <agent-tool name="board_draw" title="Draw" document="boardId"><description>Adds shapes.</description>
                <in-parameters><parameter name="boardId"/><parameter name="items" type="List"/><parameter name="color"/></in-parameters>
                <preview><script>return {words: `adds ${items.length}`, tells: color ? [] : ['items']}</script></preview>
                <take-back><script>return { gone: inverse }</script></take-back>
                <actions><script>return { on: boardId, shapes: items.map((item) => item.shape), inverse: items.length }</script></actions></agent-tool>
            <widgets><label text="board"/></widgets></screen>"#,
    )
    .unwrap();
    let context = ExecutionContextFactory::test_context_with_components(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
        vec![moqui_core::context::ComponentInfo {
            name: "webroot".to_string(),
            version: String::new(),
            location: dir.clone(),
            depends_on: Vec::new(),
            purposes: Vec::new(),
        }],
    );
    let result = run_in(
        &context,
        r#"
feature("a tool", {
    expect() {
        const page = "/Board?boardId=B1"
        const offered = agentTools(page)
        assert.equal(offered.skill.text, "Draw.")
        assert.equal(offered.tools.length, 1)
        const tool = offered.tools[0]
        assert.equal(`${tool.name} ${tool.document} ${tool.readOnly} ${tool.hasPreview}`, "board_draw boardId false true")
        assert.equal(Object.keys(tool.inputSchema.properties).sort().join(), "color,items")
        const drawn = agentTool(page, "board_draw", { items: [{ shape: "note" }] })
        assert.equal(drawn.on, "B1")
        assert.equal(drawn.shapes.join(), "note")
        assert.equal(drawn.inverse, undefined)
        const undo = agentTool(page, "board_draw", { items: [1, 2] }, { inverse: true })
        assert.equal(`${undo.inverse} ${undo.value.on} ${undo.messages.length}`, "2 B1 0")
        assert.equal(agentTool(page, "board_draw", { items: [1, 2] }, { takeBack: undo.inverse }).gone, 2)
        assert.equal(agentTool(page, "board_draw", { items: [1, 2] }, { preview: true }), "adds 2")
        assert.deepEqual(agentTool(page, "board_draw", { items: [1, 3] }, { untold: true }), [])
        assert.deepEqual(agentTool(page, "board_draw", { items: [1, 3], color: "red" }, { untold: true }), ["color", "items"])
        assert.throws(() => agentTool(page, "board_draw", { boardId: "B2" }), /is the page's/)
        assert.throws(() => agentTool(page, "no_tool"), /has no tool no_tool/)
    },
})
"#,
        &RunOptions::default(),
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(result.setup_failure.is_none(), "{:?}", result.setup_failure);
    assert_eq!(outcomes(&result), vec![("a tool".to_string(), "passed")], "{result:?}");
}
