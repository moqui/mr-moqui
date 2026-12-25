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
