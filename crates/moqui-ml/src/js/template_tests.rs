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

//! `ec.ml.chat_template` renders Qwen3's real chat template exactly as transformers' `apply_chat_template` does
//! (testdata/js/chat_template.json, made by testdata/gen/js_chat_template.py), and the template helpers.

use super::template::strftime;
use super::test_util::js;

#[test]
fn qwen3_template_renders_as_transformers_does() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/js/chat_template.json");
    let fx: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let js = js();
    let template = serde_json::to_string(&fx["template"]).unwrap();
    for c in fx["conversations"].as_array().unwrap() {
        let args = c["js"].as_str().unwrap();
        let source = format!("((a) => ec.ml.chat_template({template}, a[0], a[1]))({args})");
        let got = js.text(&source);
        assert_eq!(got, c["expected"].as_str().unwrap(), "{}", c["name"]);
    }
}

#[test]
fn template_errors_are_catchable_and_named() {
    let js = js();
    let message =
        js.text("try { ec.ml.chat_template(\"{{ raise_exception('no system role') }}\", []) } catch (e) { e.message }");
    assert!(
        message.contains("chat_template") && message.contains("no system role"),
        "{message}"
    );
    let syntax = js.error("ec.ml.chat_template('{% for %}', [])");
    assert!(syntax.starts_with("Error: chat_template"), "{syntax}");
    // tojson writes Python's json.dumps
    let json = js.text("ec.ml.chat_template('{{ x | tojson }} {{ y | tojson(indent=2) }}', [], {x: {b: 1.5, a: [true, null, 'é\\n']}, y: [1]})");
    assert_eq!(json, "{\"b\": 1.5, \"a\": [true, null, \"é\\n\"]} [\n  1\n]");
}

#[test]
fn strftime_formats_utc() {
    // 2026-12-06 13:05:09 UTC was a Sunday
    assert_eq!(
        strftime("%Y-%m-%d %H:%M:%S %a %b %-d %j", 1_796_562_309),
        "2026-12-06 13:05:09 Sun Dec 6 340"
    );
}

#[test]
fn a_long_chain_in_a_template_is_read_and_a_longer_tag_or_template_is_not() {
    let start = std::time::Instant::now();
    let chain = |first: &str, links: usize| format!("{{{{ {first}{} }}}}", "+1".repeat(links));
    let vars = || vec![("x".to_string(), minijinja::Value::from(1))];
    let render = |template: String| super::chat_template(&template, vars()).map_err(|e| e.to_string());
    for first in ["1", "x"] {
        assert_eq!(render(chain(first, 4_900)).unwrap(), "4901");
        let refused = render(chain(first, 5_100)).unwrap_err();
        assert!(refused.contains("more than 10000 names"), "{refused}");
    }
    let refused = render(" ".repeat(270_000)).unwrap_err();
    assert!(refused.contains("at most 262144 are read"), "{refused}");
    // a map in one tag, as of the languages a model translates
    let languages: Vec<String> = (0..1_200).map(|n| format!("'l{n}': 'Language {n}'")).collect();
    let map = format!("{{% set names = {{{}}} %}}{{{{ names['l7'] }}}}", languages.join(", "));
    assert_eq!(render(map).unwrap(), "Language 7");
    // as many of the longest tags as fit
    render(chain("x", 4_900).repeat(26)).unwrap();
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn a_runaway_template_is_stopped_quickly() {
    let js = js();
    let start = std::time::Instant::now();
    for template in [
        "{% for a in range(100000) %}{% for b in range(100000) %}x{% endfor %}{% endfor %}",
        "{% set ns = namespace(s='ab') %}{% for i in range(64) %}{% set ns.s = ns.s ~ ns.s %}{% endfor %}{{ ns.s | length }}",
        "{% macro f(n) %}{{ f(n + 1) }}{% endmacro %}{{ f(0) }}",
        "{{ [1] | tojson(indent=4000000000) }}",
        "{% set ns = namespace(v=[1]) %}{% for i in range(100000) %}{% set ns.v = [ns.v] %}{% endfor %}{{ ns.v | tojson }}",
        "{% set ns = namespace(v=[1]) %}{% for j in range(100000) %}{% for i in range(100000) %}{% set ns.v = [ns.v] %}{% endfor %}{% endfor %}",
        "{% set ns = namespace(v=[1]) %}{% for i in range(40) %}{% set ns.v = [ns.v, ns.v] %}{% endfor %}{{ ns.v | tojson }}",
        "{% set s = range(20000) | list %}{% for i in range(100000) %}{% set x = s | tojson %}{% endfor %}",
        // a namespace in itself, and in another that is in it
        "{% set a = namespace(v=1) %}{% set b = namespace(v=1) %}{% set a.v = a %}{% set b.v = b %}{{ a == b }}",
        "{% set a = namespace(v=1) %}{% set b = namespace(v=a) %}{% set a.v = [{'b': b}] %}{{ a | string }}",
        "{% set a = namespace(v=1) %}{% set a.v %}{% endset %}{% set a.v | default(a, true) %}{% endset %}{{ a ~ '' }}",
        "{% set ns = namespace(v=[1]) %}{% for i in range(100000) %}{% set ns.v = {'a': (ns.v, 1)} %}{% endfor %}{{ ns.v ~ '' }}",
        "{% set ns = namespace(v=[1]) %}{% for i in range(100000) %}{% set ns.v = ns.v + [i] %}{% endfor %}{{ ns.v }}",
        "{% set moqui_kept_ = [1] %}",
    ] {
        let message = js.text(&format!(
            "try {{ ec.ml.chat_template({template:?}, []); 'rendered' }} catch (e) {{ e.message }}"
        ));
        assert!(message.starts_with("chat_template"), "{template}: {message}");
    }
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn a_value_as_deep_as_a_template_can_write_it_prints_and_compares() {
    let js = js();
    // the deepest list the parser takes in one expression, and one more
    let list = |depth: usize| format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
    let render = |template: &str| {
        js.text(&format!(
            "try {{ ec.ml.chat_template({template:?}, []) }} catch (e) {{ 'refused: ' + e.message }}"
        ))
    };
    let deepest = (1..200)
        .take_while(|depth| !render(&format!("{{{{ {} | length }}}}", list(*depth))).starts_with("refused"))
        .last()
        .unwrap();
    assert!(deepest > 30, "{deepest}");
    let deep = list(deepest);
    assert_eq!(render(&format!("{{{{ {deep} }}}}")), deep);
    assert_eq!(render(&format!("{{{{ {deep} == {deep} }}}}")), "True");
    // each level of a macro that calls itself adds as many
    let part = |inner: &str| format!("{}{inner}{}", "[".repeat(deepest / 2), "]".repeat(deepest / 2));
    let nested = render(&format!(
        "{{% macro f(v, w, n) %}}{{% if n %}}{{{{ f({0}, {1}, n - 1) }}}}{{% else %}}{{{{ v == w }}}} {{{{ (v ~ '') | length }}}}\
         {{% endif %}}{{% endmacro %}}{{{{ f(1, 1, 4) }}}}",
        part("v"),
        part("w")
    ));
    assert_eq!(nested, format!("True {}", 2 * 4 * (deepest / 2) + 1));
}

#[test]
fn what_a_template_keeps_is_as_it_was_assigned() {
    let js = js();
    let same = |template: &str, expected: &str| {
        let got = js.text(&format!(
            "ec.ml.chat_template({template:?}, [{{role: 'user', content: 'a'}}, {{role: 'tool', content: 'b'}}])"
        ));
        assert_eq!(got, expected, "{template}");
    };
    same(
        "{%- set ns = namespace(a=0, b=[]) -%} {%- for m in messages -%} {%- set ns.a = ns.a + 1 -%} \
          {%- set ns.b = ns.b + [m.role] -%} {%- endfor -%} {{ ns.a }} {{ ns.b }} {{ ns.b | length }} {{ ns.b[1] }}",
        "2 ['user', 'tool'] 2 tool",
    );
    same(
        "{% set ns = namespace(m=messages) %}{% set ns.m = ns.m[1:] %}{{ ns.m[0].content }}{{ ns.m | tojson }}",
        "b[{\"role\": \"tool\", \"content\": \"b\"}]",
    );
    same(
        "{% set ns = namespace(t=1) %}{% set ns.t = 'x', 2 %}{{ ns.t }}{% set a, b = (1, [2]) %}{{ a }}{{ b }}\
          {% set ns.t = 'a %} b' if messages else none %}{{ ns.t }}{% set ns.t %}x{% endset %}{{ ns.t }}",
        "('x', 2)1[2]a %} bx",
    );
    same("{% raw %}{% set ns.a = [1] %}{% endraw %}{% set x = {'k': [messages[0].role]} %}{{ x.k }}{% set y = missing %}{{ y }}",
        "{% set ns.a = [1] %}['user']");
}

/// transformers' `{% generation %}` tag (Qwen4's template) renders its body as it is, its whitespace control kept.
#[test]
fn the_generation_tag_renders_its_body() {
    let out = js().text(
        "ec.ml.chat_template('{% for m in messages %}<{{ m.role }}>\\n  {%- generation -%}\\n  {{ m.content }}\\n  \
         {%- endgeneration -%}\\n</{{ m.role }}>{% endfor %}{% generation %}!{% endgeneration %}', \
         [{role: 'assistant', content: 'hi'}])",
    );
    assert_eq!(out, "<assistant>hi</assistant>!");
}
