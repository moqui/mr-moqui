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

//! Script facade: server expressions, templates and XML actions on quickjs-oxide.

mod actions;
pub mod bounded;
pub mod engine;
pub mod host;
pub(crate) mod oxide;
pub mod parse;
pub(crate) mod preview;
pub(crate) mod run;
mod runtime;
pub mod standalone;
pub mod template;
pub(crate) mod text;
pub mod theme;
pub(crate) mod trace;
pub(crate) mod walker;

pub use run::{declare_thread_stack, spawn_script_thread, ReleaseScope};

pub(crate) use actions::run_actions_at;
pub use actions::{
    check_actions, condition_source, eval_condition_element, eval_condition_group, generated_source,
    generated_source_with, run_actions, PreparedActions,
};
pub(crate) use actions::{is_empty_value, is_groovy_false};
pub(crate) use bounded::BoundedMap;
pub(crate) use parse::check_program;
pub use parse::{parse_js, syntax_error, untrusted_js_error, MAX_CHECKED};
#[cfg(test)]
pub(crate) use runtime::script_time_remaining;
pub use runtime::{
    clear_context_stack, context_value, engine_counters, engine_memory, eval_field_value, eval_map, eval_value, expand,
    push_context_frame, release_idle_runtime, run_script, run_script_location, script_list_values, set_context_name,
    set_widget_wrap, take_context_value, top_context_entries,
};
pub(crate) use runtime::{
    context_combined, invoke_web_handler, mark_request_thread, put_context_all, value_entity_name, value_field,
    with_real_ec, with_screen_runner, WidgetWrap,
};
pub use runtime::{
    engine_stats, eval_condition, expand_localized, ContextFrame, DeadlineGuard, EngineMemory, EngineStats,
    IsolatedContext,
};
pub use runtime::{forget_scripts, oxide_heap_line};
pub use trace::traced;
// for the test harnesses outside this crate: moqui-devkit's spec engine, moqui-llm's agent specs
pub use runtime::{eval_named_value, install_spec_global, js_error, value_items, value_map};
// a thread whose scripts the host does not trust with the server's functions (a load run's users)
pub(crate) use runtime::host_call_allowed;
pub use runtime::{
    interrupt_thread_on, limit_thread_scripts, restrict_host_calls, thread_interrupted, HostCallsLifted,
};

#[cfg(test)]
mod tests {
    use super::{parse_js, run_actions, syntax_error};

    /// A file's first syntax error names its place: a spec whose feature object calls `checkData` where a member goes.
    #[test]
    fn a_syntax_error_names_its_place() {
        assert_eq!(
            syntax_error("spec({})\nfeature(\"a\", { expect() { 1 == 1 } })\nreturn 1\n"),
            None
        );
        let text = "feature(\"a\", {\n    expect() { 1 == 1 },\n    checkData(`<x/>`)\n})\n";
        let (offset, message) = syntax_error(text).expect("a syntax error");
        assert!(offset >= text.find("checkData").unwrap(), "{offset}: {message}");
        assert!(!message.is_empty());
    }

    /// Untrusted text nested as deep as its length allows is checked without overflowing a stack, from a caller with a
    /// small one: each chain oxc recurses through, up to MAX_CHECKED; a longer text is not checked.
    #[test]
    fn untrusted_text_nested_deep_does_not_overflow() {
        use super::{untrusted_js_error, MAX_CHECKED};
        let small_stack = |source: String| {
            std::thread::Builder::new()
                .stack_size(256 * 1024)
                .spawn(move || (syntax_error(&source).is_some(), untrusted_js_error(&source).is_some()))
                .unwrap()
                .join()
                .expect("checked in a 256 KiB stack")
        };
        for chain in ["(", "[", "{", "!", "-", "x=>", "a=", "a?b:", "`${"] {
            let deep = chain.repeat(MAX_CHECKED / chain.len() - 1);
            // unclosed, so both find an error; the point is that they come back
            assert_eq!(small_stack(deep), (true, true), "{chain}");
        }
        // closed, the deepest a text within the cap holds is read through: it parses
        let half = MAX_CHECKED / 2 - 1;
        let closed = format!("{}1{}", "(".repeat(half), ")".repeat(half));
        assert_eq!(small_stack(closed), (false, false), "nested to the cap, closed");
        let long = "(".repeat(MAX_CHECKED + 1);
        assert_eq!(small_stack(long), (false, false), "a text past the cap is not checked");
    }

    /// A module whose top level only declares may be kept for a run; one with a memo, a call or a read of a name it does
    /// not declare (a context value) may not.
    #[test]
    fn a_module_that_only_declares_is_inert() {
        use super::parse::module_is_inert;
        let lib = r#"
            const lib = ec.resource.script("component://framework/service/Lib.js")
            const {find, one} = lib
            const P = "mantle.product.", E = P + "ProductPrice"
            const LIMIT = 24 * 7
            const kinds = new Set(["a", "b"])
            const table = {open: {label: "Open", statuses: ["A"]}}
            const policy = lib.policy
            function execute(op, input) { return operations[op](input) }
            const operations = {find, run: input => one(E, input)};
            ({execute, LIMIT})
        "#;
        assert!(module_is_inert(lib));
        assert!(
            !module_is_inert("let memo = null\nfunction f() { return memo }\n({f})"),
            "a memo"
        );
        assert!(
            !module_is_inert("const rows = ec.entity.find('X').list()\n({rows})"),
            "rows read at load"
        );
        assert!(!module_is_inert("const user = partyId\n({user})"), "a context name");
        assert!(
            !module_is_inert("const table = {}\ntable.a = 1\n({table})"),
            "a change at load"
        );
        assert!(!module_is_inert("function f() {}\nf()"), "a value computed at load");
    }

    /// A label table of localized literal texts is inert: the run is in one session locale. A localization of a value
    /// that is not a literal, in a locale named, or through a helper that does more than localize is not.
    #[test]
    fn a_table_of_localized_literals_is_inert() {
        use super::parse::module_is_inert;
        let lib = r#"
            const L = text => ec.l10n.localize(text)
            const M = (words) => ec.l10n.localize(words)
            const states = {open: ec.l10n.localize("Open"), done: L("Done"), held: M("Held")}
            const order = [L("First"), ec.l10n.localize('Second')]
            function label(key) { return states[key] || L(key) }
            ({label, order})
        "#;
        assert!(module_is_inert(lib));
        assert!(
            !module_is_inert("const name = ec.l10n.localize(partyId)\n({name})"),
            "a context value localized"
        );
        assert!(
            !module_is_inert("const name = ec.l10n.localize('Open', 'es')\n({name})"),
            "a locale named"
        );
        assert!(
            !module_is_inert("const L = text => ec.l10n.localize(text + '!')\nconst a = L('Open')\n({a})"),
            "a helper that changes the text"
        );
        assert!(
            !module_is_inert("const L = text => ec.l10n.format(text)\nconst a = L('Open')\n({a})"),
            "a helper that is not a localization"
        );
        assert!(
            !module_is_inert("const a = ec.l10n.expand('Open ${x}')\n({a})"),
            "other l10n calls"
        );
    }

    #[test]
    fn parse_js_accepts_arithmetic_and_actions_return_ok() {
        parse_js("1 + 1").unwrap();
        parse_js("{a: b, c: [1, 2]}").unwrap();
        assert!(parse_js("def x = 1").is_err());
        assert!(parse_js("a b").is_err());
        run_actions("<actions/>").unwrap();
    }

    #[test]
    fn groovy_hints_find_closure_calls_and_arrows() {
        use super::parse::{has_closure_call, has_groovy_arrow};
        assert!(has_closure_call("list.each { it }"));
        assert!(has_closure_call("each{"));
        assert!(has_closure_call("x.findAll{ a } + list.sort {"));
        assert!(!has_closure_call("list.forEach(x => x)"));
        assert!(!has_closure_call("eachItem { }"));
        assert!(!has_closure_call("preeach { }"));
        assert!(!has_closure_call("\u{e9}each(1)"));
        assert!(has_closure_call("\u{e9} each {"));
        assert!(has_groovy_arrow("{ a -> a }"));
        assert!(has_groovy_arrow("->"));
        assert!(!has_groovy_arrow("a => a"));
        assert!(!has_groovy_arrow("a =-> b"));
    }
}
