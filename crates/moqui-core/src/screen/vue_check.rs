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

//! Whether Vue accepts a qvt template. The vendored compiler bundle (`webroot/libs/vue/compiler-dom.cjs.js`)
//! runs in a quickjs-oxide runtime of its own and compiles each template as the browser build does, as the template of a
//! component. This is the check that "the qvt response is a component the Vue 3 compiler can compile" (Gate 3) runs
//! for the fixture screens, and the compiler the server-static work compiles with.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use crate::script::standalone::Standalone;

use crate::context::Error;

const MEMORY_LIMIT: usize = 256 * 1024 * 1024;

/// Compile each template, wrapped in a `div` as the client wraps a screen, and return the compiler errors as
/// `"<index>: <code> <message> at <line>:<column>"`. An empty list means every template compiled.
///
/// # Errors
///
/// Returns an error when the compiler bundle does not load or the compile script itself fails.
pub fn compile_errors(compiler_source: &str, templates: &[String]) -> Result<Vec<String>, Error> {
    let count = u32::try_from(templates.len().max(1)).unwrap_or(u32::MAX);
    compile_errors_within(compiler_source, templates, COMPILE_TIME_LIMIT.saturating_mul(count))
}

/// [`compile_errors`], with the compile script stopped once `limit` has passed.
fn compile_errors_within(compiler_source: &str, templates: &[String], limit: Duration) -> Result<Vec<String>, Error> {
    // A template that sends the compiler into a loop stops at the deadline instead of holding the worker.
    let js = Standalone::start(MEMORY_LIMIT, past_deadline);
    let list = serde_json::to_string(templates).map_err(|err| Error::new(err.to_string()))?;
    {
        load_compiler(&js, compiler_source)?;
        let script = format!(
            "(function () {{ var errors = []; {list}.forEach(function (template, index) {{
                VueCompilerDOM.compile('<div>' + template + '</div>', {{ mode: 'function', hoistStatic: false,
                    onError: function (err) {{ errors.push(index + ': ' + err.code + ' ' + err.message + (err.loc ? ' at ' + err.loc.start.line + ':' + err.loc.start.column : '')); }} }});
            }}); return JSON.stringify(errors); }})()"
        );
        let _until = Until::after(limit);
        let json: String = js
            .text(&script)
            .map_err(|err| Error::new(format!("the Vue compiler failed: {err}")))?;
        serde_json::from_str(&json).map_err(|err| Error::new(err.to_string()))
    }
}

/// Whether the compile deadline of this thread has passed: the runtimes' interrupt.
fn past_deadline() -> bool {
    COMPILE_DEADLINE.with(Cell::get).is_some_and(|at| Instant::now() >= at)
}

/// The deadline of what this thread runs in such a runtime, lifted when dropped.
struct Until;

impl Until {
    fn after(limit: Duration) -> Self {
        COMPILE_DEADLINE.with(|deadline| deadline.set(Some(Instant::now() + limit)));
        Self
    }
}

impl Drop for Until {
    fn drop(&mut self) {
        COMPILE_DEADLINE.with(|deadline| deadline.set(None));
    }
}

/// Run the compiler's bundle in `js`, stopped at a deadline of its own: a project may have its own copy of it.
fn load_compiler(js: &Standalone, source: &str) -> Result<(), Error> {
    load_compiler_within(js, source, COMPILE_TIME_LIMIT)
}

fn load_compiler_within(js: &Standalone, source: &str, limit: Duration) -> Result<(), Error> {
    let _until = Until::after(limit);
    js.run(source)
        .map_err(|err| Error::new(format!("the Vue compiler did not load: {err}")))
}

/// A runtime that has the compiler loaded, kept for the thread: loading the bundle costs more than a compile.
struct Compiler {
    js: Standalone,
}

thread_local! {
    static COMPILER: RefCell<Option<(u64, Compiler)>> = const { RefCell::new(None) };
    static COMPILE_DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// How long the load of the compiler, and one template compile, may run.
const COMPILE_TIME_LIMIT: Duration = Duration::from_secs(20);

fn compiler_for(source: &str) -> Result<Compiler, Error> {
    // `compile_render` sets `COMPILE_DEADLINE`: without the interrupt a template that loops the compiler never stops.
    let js = Standalone::start(MEMORY_LIMIT, past_deadline);
    load_compiler(&js, source)?;
    Ok(Compiler { js })
}

/// The whole compiler text, so an edited bundle of the same length starts a new runtime. Compiles are rare: once per
/// screen definition that is server-static.
fn source_key(source: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

/// Compile a template to a render function, as the server-static qvt does when it caches a screen: `prefixIdentifiers`
/// output, so the code reads the scope as `_ctx.name` and has no `with`. The result is the body of a function of `Vue`
/// that returns `render(_ctx, _cache)`.
///
/// # Errors
///
/// Returns an error when the compiler does not load or reports any error for the template.
pub fn compile_render(compiler_source: &str, template: &str) -> Result<String, Error> {
    compile_render_within(compiler_source, template, COMPILE_TIME_LIMIT)
}

/// [`compile_render`], with the compile stopped once `limit` has passed.
fn compile_render_within(compiler_source: &str, template: &str, limit: Duration) -> Result<String, Error> {
    let key = source_key(compiler_source);
    COMPILER.with(|slot| {
        if slot.borrow().as_ref().is_none_or(|(held, _)| *held != key) {
            *slot.borrow_mut() = Some((key, compiler_for(compiler_source)?));
        }
        let guard = slot.borrow();
        let (_, compiler) = guard.as_ref().ok_or_else(|| Error::new("the Vue compiler did not start"))?;
        let input = serde_json::to_string(template).map_err(|err| Error::new(err.to_string()))?;
        let script = format!(
            "(function () {{ var errors = []; var result = VueCompilerDOM.compile({input}, {{ prefixIdentifiers: true, mode: 'function',
                onError: function (err) {{ errors.push(err.code + ' ' + err.message + (err.loc ? ' at ' + err.loc.start.line + ':' + err.loc.start.column : '')); }} }});
                return JSON.stringify({{ code: result.code, errors: errors }}); }})()"
        );
        let _until = Until::after(limit);
        let json: String = compiler
            .js
            .text(&script)
            .map_err(|err| Error::new(format!("the Vue compiler failed: {err}")))?;
        let parsed: serde_json::Value = serde_json::from_str(&json).map_err(|err| Error::new(err.to_string()))?;
        let errors: Vec<String> = parsed["errors"]
            .as_array()
            .map(|list| list.iter().filter_map(|item| item.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        if !errors.is_empty() {
            return Err(Error::new(format!("the Vue compiler rejected the template: {}", errors.join("; "))));
        }
        parsed["code"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| Error::new("the Vue compiler gave no code"))
    })
}

/// The string templates of the client components: each script is run in a runtime of its own (the client loads
/// `MoquiLib.js` and then `WebrootVue.qvt.js`), and each entry of `moqui.qvt.components` that has a template is
/// answered as its name, the template, and the hash `qvt.templateHash` gives. A definition registered under two names
/// is answered once.
///
/// # Errors
///
/// Returns an error when a script does not run.
pub fn component_templates(scripts: &[&str]) -> Result<Vec<(String, String, String)>, Error> {
    let js = Standalone::start(MEMORY_LIMIT, || false);
    {
        for script in scripts {
            js.run(script)
                .map_err(|err| Error::new(format!("a client script did not run: {err}")))?;
        }
        let json: String = js
            .text(
                "(function () { var qvt = globalThis.moqui.qvt; var seen = []; var out = [];
                    Object.keys(qvt.components).sort().forEach(function (name) {
                        var comp = qvt.components[name];
                        if (typeof comp.template !== 'string' || seen.indexOf(comp) >= 0) return;
                        seen.push(comp);
                        out.push([name, comp.template, qvt.templateHash(comp.template)]);
                    });
                    return JSON.stringify(out); })()",
            )
            .map_err(|err| Error::new(format!("the client components could not be read: {err}")))?;
        serde_json::from_str(&json).map_err(|err| Error::new(err.to_string()))
    }
}

/// `WebrootVue.qvt.render.js`: the render function of each client component, compiled as a server-static template is
/// (`prefixIdentifiers`, no `with`), with the hash of the template it came from.
///
/// # Errors
///
/// Returns an error when a script does not run or the compiler rejects a template.
pub fn precompiled_components(compiler_source: &str, scripts: &[&str]) -> Result<String, Error> {
    let templates = component_templates(scripts)?;
    renders_file(
        compiler_source,
        &templates,
        "WebrootVue.qvt.js",
        "client_components_are_precompiled",
    )
}

/// The render functions of the components a script registers that `base` (the scripts loaded before it) does not, as
/// a file of their own that loads with that script (`WebrootCall.render.js`, loaded with `WebrootCall.js`): `base` and
/// then `added` are run, and only the components `added` brought are compiled. `source_name` names the script in the
/// file's header, `test_name` the test that makes it again.
///
/// # Errors
///
/// Returns an error when a script does not run or the compiler rejects a template.
pub fn precompiled_added_components(
    compiler_source: &str,
    base: &[&str],
    added: &str,
    source_name: &str,
    test_name: &str,
) -> Result<String, Error> {
    let before: std::collections::HashSet<String> = component_templates(base)?
        .into_iter()
        .map(|(name, _, _)| name)
        .collect();
    let mut all: Vec<&str> = base.to_vec();
    let at = all.len().saturating_sub(1);
    // the added script runs before the last of base (WebrootVue.qvt.js, which registers moqui.qvtComponents)
    all.insert(at, added);
    let templates: Vec<_> = component_templates(&all)?
        .into_iter()
        .filter(|(name, _, _)| !before.contains(name))
        .collect();
    renders_file(compiler_source, &templates, source_name, test_name)
}

/// A file of render functions: each entry merged into `moqui.qvtRenders`, which `qvt.applyRenders` (and
/// `qvt.registerLate`) use while an entry's hash matches its template, so the files may load in any order before the
/// client starts.
fn renders_file(
    compiler_source: &str,
    templates: &[(String, String, String)],
    source_name: &str,
    test_name: &str,
) -> Result<String, Error> {
    let mut out = format!(
        "/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */\n\n\
         // Generated from the component templates of {source_name}; do not edit. Make it again with\n\
         //   UPDATE_GOLDEN=1 cargo test -p moqui-core --lib {test_name}\n\
         // qvt.applyRenders uses an entry only while its hash matches the template (plans/archive/QvtServerStatic.md, Page build).\n\
         (function (moqui) {{\n    \"use strict\";\n    moqui.qvtRenders = Object.assign(moqui.qvtRenders || {{}}, {{\n",
    );
    for (index, (name, template, hash)) in templates.iter().enumerate() {
        let code =
            compile_render(compiler_source, template).map_err(|err| Error::new(format!("component {name}: {err}")))?;
        let body = indented(&code, "            ");
        let name_lit = serde_json::to_string(name).map_err(|err| Error::new(err.to_string()))?;
        out.push_str(&format!(
            "        {name_lit}: {{ hash: \"{hash}\", make: function (Vue) {{\n{body}\n        }} }}{}\n",
            if index + 1 < templates.len() { "," } else { "" }
        ));
    }
    out.push_str("    });\n})(globalThis.moqui);\n");
    Ok(out)
}

/// The errors of Vue's compiler on a `.qvue` file's template (`text` the whole file), as the client compiles it: each with
/// its line and column in the file, both from 1, and its message. A file with no template has none.
///
/// # Errors
///
/// Returns an error when the compiler bundle does not load or the compile script itself fails.
pub fn qvue_template_errors(compiler_source: &str, text: &str) -> Result<Vec<(u32, u32, String)>, Error> {
    let Some(template) = qvue_parts(text).template else {
        return Ok(Vec::new());
    };
    // where the template begins in the file: its lines are the file's from there
    let start = template.as_ptr() as usize - text.as_ptr() as usize;
    let before = &text[..start];
    let first_line = u32::try_from(before.matches('\n').count()).unwrap_or(u32::MAX);
    let first_column = u32::try_from(before.len() - before.rfind('\n').map_or(0, |at| at + 1)).unwrap_or(0);
    let errors = compile_errors(compiler_source, &[template.to_string()])?;
    Ok(errors
        .into_iter()
        .map(|error| {
            let error = error
                .split_once(": ")
                .map_or(error.as_str(), |(_, rest)| rest)
                .to_string();
            let Some((message, place)) = error.rsplit_once(" at ") else {
                return (first_line + 1, first_column + 1, error);
            };
            let mut numbers = place.split(':').map(|part| part.trim().parse::<u32>().unwrap_or(1));
            let (line, column) = (numbers.next().unwrap_or(1), numbers.next().unwrap_or(1));
            // the template is compiled inside a `<div>` of five characters, on its first line
            let column = if line == 1 {
                first_column + column.saturating_sub(5)
            } else {
                column
            };
            (first_line + line, column.max(1), message.to_string())
        })
        .collect())
}

/// A screen of a `.qvue` file, bundled with a client that has no template compiler and no `unsafe-eval` (the desktop
/// client's shell, plans/archive/Mobile-Desktop.md §4 "Bundled shell and host contracts"): its name, and its file's text.
pub struct BundledQvue<'a> {
    pub name: &'a str,
    pub source: &'a str,
}

/// The parts of a `.qvue` file as `moqui.parseVue` (MoquiLib.js) finds them: the template, the script with its
/// attributes, and the style with whether it is scoped.
struct QvueParts<'a> {
    template: Option<&'a str>,
    script: Option<(&'a str, &'a str)>,
    style: Option<(&'a str, bool)>,
}

/// As `parseVue`: the first `<tag` followed by a space or `>`, to its `</tag>` (lower case matched), the template to
/// the last `</template>` before the `<script` or `<style` tag, as a template may hold templates and a script's
/// strings may too (as the stamp scan, `qvue_elements`, finds it; `parseVue` goes on to the last one, into the script,
/// which the runtime compiler drops with its unclosed `<script>`).
fn qvue_parts(text: &str) -> QvueParts<'_> {
    let lower = text.to_ascii_lowercase();
    let part = |tag: &str| -> Option<(&str, &str)> {
        let opening = format!("<{tag}");
        let mut from = 0;
        let open_at = loop {
            let at = from + lower.get(from..)?.find(&opening)?;
            let next = text.get(at + opening.len()..)?.chars().next();
            if next.is_some_and(|c| c == '>' || c.is_whitespace()) {
                break at;
            }
            from = at + 1;
        };
        let start = open_at + lower.get(open_at..)?.find('>')? + 1;
        let attrs = text.get(open_at + opening.len()..start - 1).unwrap_or("");
        let close = if tag == "template" {
            let tail = ["<script", "<style"]
                .iter()
                .filter_map(|tag| crate::screen::stamp::qvue_tag(text, start, tag))
                .min()
                .unwrap_or(text.len());
            text[..tail].rfind("</template>")?
        } else {
            start + lower.get(start..)?.find(&format!("</{tag}>"))?
        };
        (close >= start).then(|| (attrs, &text[start..close]))
    };
    QvueParts {
        template: part("template").map(|(_, body)| body),
        script: part("script").filter(|(_, body)| !body.trim().is_empty()),
        style: part("style")
            .filter(|(_, body)| !body.trim().is_empty())
            .map(|(attrs, body)| (body, attrs.contains("scoped"))),
    }
}

/// A `.qvue` script as the body of a function that returns its component, as `moqui.parseVue` runs it: a leading
/// `export default` returns the object, and a leading `define(` its result.
fn script_body(script: &str) -> String {
    let source = script.trim();
    let after_default = source
        .strip_prefix("export")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map(str::trim_start)
        .and_then(|rest| rest.strip_prefix("default"))
        .filter(|rest| rest.starts_with(char::is_whitespace));
    if let Some(rest) = after_default {
        format!("return {}", rest.trim_start())
    } else if source
        .strip_prefix("define")
        .is_some_and(|rest| rest.trim_start().starts_with('('))
    {
        format!("return {source}")
    } else {
        source.to_string()
    }
}

/// The templates a `.qvue` script's component needs render functions for: its own string `template` (path `[]`,
/// which takes the place of the file's, as in `parseVue`) and those of the components under `components`, each object
/// once (a component used twice, or one that lists itself, is found once). The script runs in a runtime of
/// its own, with a stand-in `moqui`, under the compile deadline; one that does not run there is an error, since the
/// bundle would not run either.
fn script_templates(script: &str, limit: Duration) -> Result<Vec<(Vec<String>, String)>, Error> {
    let js = Standalone::start(MEMORY_LIMIT, past_deadline);
    let source = format!(
        "(function () {{ var moqui = {{ define: function (a, b, c) {{ var cb = typeof a === 'string' ? (c || b) : (b === undefined ? a : b);
            return typeof cb === 'function' ? cb() : cb; }} }};
            var module = {{ exports: {{}} }}; var define = moqui.define;
            var returned = (function (exports) {{\n{}\n}})(module.exports);
            var comp = returned !== undefined ? returned : module.exports; var out = []; var seen = [];
            (function walk(c, path) {{ if (!c || typeof c !== 'object' || seen.indexOf(c) >= 0) return; seen.push(c);
                if (typeof c.template === 'string') out.push([path, c.template]);
                var cs = c.components; if (!cs || typeof cs !== 'object') return;
                Object.keys(cs).sort().forEach(function (name) {{ walk(cs[name], path.concat([name])); }}); }})(comp, []);
            return JSON.stringify(out); }})()",
        script_body(script)
    );
    let _until = Until::after(limit);
    let found: String = js
        .text(&source)
        .map_err(|err| Error::new(format!("its script did not run: {err}")))?;
    serde_json::from_str(&found).map_err(|err| Error::new(err.to_string()))
}

/// Literal template properties of client-only code. Looking at syntax keeps package initialization
/// in the browser even when it happens at the top level of a qvue script.
fn literal_templates(script: &str) -> Result<std::collections::BTreeSet<String>, Error> {
    crate::script::parse::on_parse_stack(|| {
        let source = format!("(function(){{\n{}\n}})", script_body(script));
        let arena = oxc_allocator::Allocator::default();
        let parsed = oxc_parser::Parser::new(&arena, &source, oxc_span::SourceType::default()).parse();
        if parsed.fatal_error || parsed.diagnostics.has_errors() {
            return Err(Error::new("Invalid qvue component script"));
        }
        let tree: serde_json::Value = serde_json::from_str(&parsed.program.to_estree_json(false, false))
            .map_err(|err| Error::new(err.to_string()))?;
        let mut found = std::collections::BTreeSet::new();
        let mut nodes = vec![&tree];
        while let Some(node) = nodes.pop() {
            match node {
                serde_json::Value::Object(fields) => {
                    nodes.extend(fields.values());
                    if node["type"] == "Property"
                        && (node["key"]["name"] == "template" || node["key"]["value"] == "template")
                    {
                        let value = &node["value"];
                        let text = value["value"].as_str().or_else(|| {
                            let parts = value["quasis"].as_array()?;
                            (parts.len() == 1)
                                .then(|| parts[0]["value"]["cooked"].as_str())
                                .flatten()
                        });
                        if let Some(text) = text {
                            found.insert(text.to_string());
                        }
                    }
                }
                serde_json::Value::Array(items) => nodes.extend(items),
                _ => {}
            }
        }
        Ok(found)
    })?
}

/// Indent each line that has text.
fn indented(text: &str, by: &str) -> String {
    text.lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{by}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A render function's code as the bundle has it: compiled from `template`, with no `with` or eval in it.
fn bundled_render(compiler_source: &str, template: &str) -> Result<String, Error> {
    let code = compile_render(compiler_source, template)?;
    for banned in ["with (", "with(", "new Function", "eval("] {
        if code.contains(banned) {
            return Err(Error::new(format!("the compiled render has {banned}")));
        }
    }
    Ok(indented(&code, "                "))
}

/// The script of bundled `.qvue` screens: `moqui.qvtBundled[name] = { make(Vue) }`, where `make` runs the file's script
/// and answers `{ component, style, scoped }`, the component with render functions compiled from its templates (the
/// file's, and its components' string templates, set in place) as server-static templates are (`prefixIdentifiers`,
/// no `with`). The client evaluates no text, so it runs under a CSP without `unsafe-eval` on the runtime build of Vue.
/// `moqui.bundledComponent(name)` (WebrootVue.qvt.js) makes a screen the first time it is used, once Vue is there, so
/// one that fails does not take the others with it. Not strict, as `parseVue`'s script is not.
///
/// # Errors
///
/// Returns an error naming the screen when its script cannot be bundled (`<script setup>`, a module, one that does
/// not run) or the compiler rejects a template.
pub fn precompiled_qvue(compiler_source: &str, screens: &[BundledQvue<'_>]) -> Result<String, Error> {
    let mut out = String::from(
        "/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */\n\n\
         // Generated from the bundled .qvue screens of the desktop client's shell; do not edit. Make it again with\n\
         //   UPDATE_GOLDEN=1 cargo test -p moqui-core --lib bundled_screens_are_precompiled\n\
         // Each is moqui.qvtBundled[name] = { make(Vue) }, its templates compiled to render functions\n\
         // (moqui_core::screen::vue_check::precompiled_qvue); moqui.bundledComponent(name) makes it when it is first used.\n\
         (function (moqui) {\n    moqui.qvtBundled = moqui.qvtBundled || {};\n",
    );
    for screen in screens {
        let named = |err: Error| Error::new(format!("bundled screen {}: {err}", screen.name));
        let make = qvue_make(compiler_source, screen.source).map_err(named)?;
        let name_lit = serde_json::to_string(screen.name).map_err(|err| Error::new(err.to_string()))?;
        out.push_str(&format!("    moqui.qvtBundled[{name_lit}] = {make};\n"));
    }
    out.push_str("})(globalThis.moqui);\n");
    Ok(out)
}

/// The `{ make(Vue) }` object of one `.qvue` file, as [`precompiled_qvue`] registers it: `make` runs the file's script
/// and answers `{ component, style, scoped }`, the component with render functions compiled from its templates (the
/// file's, and its components' string templates, set in place), with no `with` and no eval. A `.qvue?_qvt=bundle`
/// answer registers it under the request's name ([`served_qvue`]).
///
/// # Errors
///
/// Returns an error when the script cannot be bundled (`<script setup>`, a module, one that does not run) or the
/// compiler rejects a template.
pub fn qvue_make(compiler_source: &str, source: &str) -> Result<String, Error> {
    make_qvue(compiler_source, source, false)
}

// A qvue using client libraries may touch DOM-only exports at module initialization. Compile its
// literal templates on the server and match them to the component objects after its script runs in the browser.
pub(super) fn make_qvue(compiler_source: &str, source: &str, client_libraries: bool) -> Result<String, Error> {
    let parts = qvue_parts(source);
    if let Some((attrs, _)) = parts.script {
        if attrs.contains("setup") || attrs.contains("module") {
            return Err(Error::new("a <script setup> or module script is not bundled"));
        }
    }
    let script = parts.script.map(|(_, body)| body);
    let mut templates = match script {
        Some(_) if client_libraries => Vec::new(),
        Some(script) => script_templates(script, COMPILE_TIME_LIMIT)?,
        None => Vec::new(),
    };
    // the file's template, unless the script gives the component one of its own
    if !templates.iter().any(|(path, _)| path.is_empty()) {
        if let Some(template) = parts.template {
            templates.insert(0, (Vec::new(), template.to_string()));
        }
    }
    let body = script.map(script_body).unwrap_or_default();
    let mut out = format!(
        "{{ make: function (Vue) {{\n\
         \x20       const module = {{ exports: {{}} }};\n\
         \x20       const define = moqui.define;\n\
         \x20       // the file's script as it is (not indented: a template string in it keeps its text)\n\
         \x20       const returned = (function (exports) {{\n{body}\n        }})(module.exports);\n\
         \x20       const component = Object.assign({{}}, returned !== undefined ? returned : module.exports);\n"
    );
    if client_libraries {
        if let Some(body) = script {
            let mut renderers = Vec::new();
            for literal in literal_templates(body)? {
                let code = bundled_render(compiler_source, &literal)?;
                renderers.push(format!(
                    "[{}, (function () {{\n{code}\n}})()]",
                    serde_json::json!(literal)
                ));
            }
            out.push_str(&format!(
                "        const renders = new Map([{}]);\n",
                renderers.join(",")
            ));
            out.push_str(
                "        const visited = new Set();\n        function bind(c) {
                if (!c || typeof c !== 'object' || visited.has(c)) return;
                visited.add(c);
                if (typeof c.template === 'string' && !c.render) {
                    c.render = renders.get(c.template);
                    if (!c.render) throw new Error('A bundled qvue client library screen needs a literal template');
                    delete c.template;
                }
                Object.values(c.components || {}).forEach(bind);
            }\n        bind(component);\n",
            );
        }
    }
    for (path, template) in &templates {
        let code = bundled_render(compiler_source, template)
            .map_err(|err| Error::new(format!("component {}: {err}", path.join("/"))))?;
        let mut target = String::from("component");
        for name in path {
            let lit = serde_json::to_string(name).map_err(|err| Error::new(err.to_string()))?;
            target.push_str(&format!(".components[{lit}]"));
        }
        let assignment = if client_libraries && path.is_empty() {
            "target.render ||= "
        } else {
            "target.render = "
        };
        out.push_str(&format!(
            "        {{\n\
             \x20           const target = {target};\n\
             \x20           {assignment}(function () {{\n{code}\n            }})();\n\
             \x20           delete target.template;\n\
             \x20       }}\n"
        ));
    }
    let (style, scoped) = parts.style.unwrap_or(("", false));
    let style_lit = if style.trim().is_empty() {
        "null".to_string()
    } else {
        serde_json::to_string(style).map_err(|err| Error::new(err.to_string()))?
    };
    out.push_str(&format!(
        "        return {{ component: component, style: {style_lit}, scoped: {scoped} }};\n    }} }}"
    ));
    Ok(out)
}

/// The script a `.qvue?_qvt=bundle` request is answered with (`X-Moqui-Qvt: bundled-qvue`, docs/ui/Qvt-Client.md):
/// `make`, from [`qvue_make`], registered as `moqui.qvtBundled[name]`. The name is the one the client loads it by,
/// which the server does not know (a site route or a remote frontend maps the public path to another screen path):
/// the loading script element's `data-moqui-bundle` (`moqui.loadBundledQvue`), else the script's own URL path without
/// its `.qvue`, extra path and query. So the text depends on the file alone, and its cache and `ETag` are per text. A
/// page on the runtime build of Vue loads it with a script element and makes the component with
/// `moqui.bundledComponent(name)`, so it needs no template compiler and no `unsafe-eval`.
pub fn served_qvue(make: &str) -> String {
    format!(
        "/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */\n\n\
         // A .qvue compiled for the runtime build of Vue (moqui_core::screen::vue_check::qvue_make), its templates as\n\
         // render functions; moqui.bundledComponent(name) makes it when it is first used. Its name is the one its loader\n\
         // gave (data-moqui-bundle), else this script's own path without .qvue.\n\
         (function (moqui) {{\n\
         \x20   const script = typeof document !== \"undefined\" ? document.currentScript : null;\n\
         \x20   let name = script && script.getAttribute ? script.getAttribute(\"data-moqui-bundle\") : null;\n\
         \x20   if (!name && script && script.src) {{\n\
         \x20       const path = String(script.src).replace(/^[a-z][a-z0-9+.-]*:\\/\\/[^\\/]*/i, \"\").split(/[?#]/)[0];\n\
         \x20       name = decodeURI(path).replace(/\\.qvue(\\/.*)?$/, \"\");\n\
         \x20   }}\n\
         \x20   if (!name) {{ console.error(\"A bundled .qvue loaded with no name: not registered\"); return; }}\n\
         \x20   moqui.qvtBundled = moqui.qvtBundled || {{}};\n\
         \x20   moqui.qvtBundled[name] = {make};\n\
         }})(globalThis.moqui);\n"
    )
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{compile_errors_within, compile_render_within, load_compiler_within, qvue_parts, script_templates};

    #[test]
    fn a_qvue_template_ends_before_its_script_whose_strings_may_hold_templates() {
        let text = "<!-- the screen -->\n<template><div><template v-if=\"a\"><b>x</b></template></div></template>\n\
            <script>\nconst inner = `<p><template v-if=\"b\">y</template></p>`;\nmodule.exports = { components: {} };\n</script>\n\
            <style>.a { color: red; }</style>\n";
        let parts = qvue_parts(text);
        assert_eq!(
            parts.template,
            Some(r#"<div><template v-if="a"><b>x</b></template></div>"#)
        );
        assert!(parts.script.is_some_and(|(_, body)| body.contains("const inner")));
        assert_eq!(parts.style, Some((".a { color: red; }", false)));
    }

    #[test]
    fn a_bundled_script_that_loops_stops_at_the_deadline() {
        let started = Instant::now();
        let err = script_templates("for (;;) {}", Duration::from_millis(100)).unwrap_err();
        assert!(err.to_string().contains("did not run"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_compiler_that_loops_as_it_loads_stops_at_the_deadline() {
        let js = super::Standalone::start(super::MEMORY_LIMIT, super::past_deadline);
        assert!(load_compiler_within(&js, "while (true) {}", Duration::from_millis(100)).is_err());
        // the deadline ends with the load
        assert!(!super::past_deadline());
        assert!(load_compiler_within(&js, "var VueCompilerDOM = {};", Duration::from_secs(10)).is_ok());
    }

    #[test]
    fn a_compile_that_loops_stops_at_the_deadline() {
        let looping = "var VueCompilerDOM = { compile: function () { for (;;) {} } };";
        let started = Instant::now();
        let err = compile_errors_within(looping, &["<p/>".to_string()], Duration::from_millis(100)).unwrap_err();
        assert!(err.to_string().contains("the Vue compiler failed"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_render_compile_that_loops_stops_at_the_deadline() {
        let looping = "var VueCompilerDOM = { compile: function () { for (;;) {} } };";
        let started = Instant::now();
        let err = compile_render_within(looping, "<p/>", Duration::from_millis(100)).unwrap_err();
        assert!(err.to_string().contains("the Vue compiler failed"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
