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

//! Whether a screen or a transition only reads, told from its definition (docs/ai/Assist.md "Acts in the page"): what an
//! act of Assist's in the user's own page may make the page load. It is an allow list: what is not known to read counts
//! as writing, and so does a screen that would put anything of its own into the page.
//!
//! The names are no proof: a service named `get` may write. What holds is that an act's load runs in the firm fence
//! (`super::ASSIST_ACT_HEADER`), where such a write fails. This only spares the user a screen that would fail there.
//!
//! - **A screen** reads when it renders from its XML alone (no `qvue` or `qjs`, no `render-mode` text a browser gets, no
//!   inline script), its actions only read, and so does all it loads as it is drawn: its included screens, its dynamic
//!   containers, the options and values its fields ask for.
//! - **A transition** reads when it says so (`read-only`), or has no actions and goes to a screen that reads, or its
//!   actions only read.
//! - **Actions** read when they find, set and loop, and call services whose verb or definition only reads. A script
//!   reads when it uses `ec` for nothing else and calls nothing that writes by its name.
//!
//! The root of a screen's app and the screens above it are not looked at: their actions run with every page of the app that the
//! user opens, the one in front of them too, whatever its parameters.

use std::sync::LazyLock;

use moqui_lib::error::Error;
use moqui_lib::node::MNode;
use regex::Regex;

use super::definition::{Implicit, ResponseKind, ScreenDef, TransitionDef};
use super::url::ScreenUrlInfo;
use crate::context::ExecutionContextFactory;

/// How deep a screen is followed into what it loads.
const DEPTH: u32 = 4;
/// The screens of a path whose actions every page of an app runs: the webroot, the apps root and the app's own.
const OF_EVERY_PAGE: usize = 3;

/// Children of a screen that a render of it does not run.
const NOT_RENDERED: [&str; 11] = [
    "transition",
    "transition-include",
    "subscreens",
    "web-settings",
    "macro-template",
    "shell-providers",
    "parameter",
    "client-library",
    "agent-skill",
    "agent-tool",
    "agent-tool-include",
];
/// Elements that write, run what is not known, or put something in the page that is not the framework's.
const WRITES: [&str; 13] = [
    "entity-create",
    "entity-update",
    "entity-delete",
    "entity-delete-related",
    "entity-delete-by-condition",
    "entity-data",
    "entity-sequenced-id-primary",
    "entity-sequenced-id-secondary",
    "service-group",
    "service-invoke",
    "use-iterator",
    "tree",
    "iframe",
];
/// What a `render-mode` text may be for and still reach no browser page.
const OTHER_MODES: [&str; 8] = ["tui", "text", "csv", "xml", "json", "xlsx", "xls", "xsl-fo"];
/// Attributes that name a transition a field asks as it is drawn, or as another field changes.
const FIELD_ASKS: [&str; 2] = ["dynamic-transition", "default-transition"];

/// The parts of `ec` a script may use.
static EC: LazyLock<Regex> = LazyLock::new(|| regex(r"\bec\s*(\.\s*(\w+))?"));
/// A call of a service by a literal name.
static SERVICE: LazyLock<Regex> = LazyLock::new(|| {
    regex(r#"\bec\s*\.\s*service\s*\.\s*sync\(\)\s*\.\s*name\(\s*["']([\w.#]+)["']\s*(,\s*["'](\w+)["']\s*)?\)"#)
});
/// A script of another file by a literal location, and any other way to one.
static LIBRARY: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"\bec\s*\.\s*resource\s*\.\s*script\(\s*["'](component://[\w./-]+\.js)["']\s*\)"#));
static ANY_LIBRARY: LazyLock<Regex> = LazyLock::new(|| regex(r"\bresource\s*\.\s*script\w*\s*\("));
static ANSWER: LazyLock<Regex> = LazyLock::new(|| regex(r"\.\s*send(Json|Text)(Response|Error)\s*\("));
static TAG: LazyLock<Regex> = LazyLock::new(|| regex(r"<([a-zA-Z][\w-]*)"));
/// What makes markup more than that: a handler, a component by an expression, HTML from a value.
static HANDLER: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)[\s"'](@|v-on|v-html|v-bind\s*=|:is\b|:?on[a-z]+\s*=)|\$root"#));
/// The elements of plain markup, beside Quasar's.
const PLAIN_TAGS: [&str; 20] = [
    "span", "div", "b", "i", "strong", "em", "small", "br", "p", "ul", "ol", "li", "code", "sup", "sub", "dl", "dt",
    "dd", "m-link", "template",
];
static ANY_SERVICE: LazyLock<Regex> = LazyLock::new(|| regex(r"\bec\s*\.\s*service\b"));
/// Names of what changes something, whatever it is called on.
static WRITING: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"(?x)\.\s*( create\w* | store | update\w* | delete\w* | remove(All|Preference)? | set(User)?Preference\w* | send\w* | publish\w* | write\w*
          | put(Text|Bytes|Stream|Object)\w* | execute\w* | run\w* | submit\w* | schedule\w* | commit\w* | login\w* | logout\w*
          | setAttribute | removeAttribute | setSequenced\w* | nextval | upload\w* | copy\w*To | move\w* | async | special | job )\s*\(
          | [\w\])]\s*\[ [^\]'"\d] [^\]]* \]\s*\( | \.\s*(create|createOrUpdate|store|update|delete|deleteAll|updateAll)\s*[;,)}\]]
          | \b(import|require|eval|Function|fetch|setTimeout)\s*\( | \bsessionAttributes\b | \bec\s*\["#,
    )
});
const EC_PARTS: [&str; 11] = [
    "entity",
    "resource",
    "service",
    "user",
    "l10n",
    "logger",
    "message",
    "context",
    "web",
    "transaction",
    "artifactExecution",
];

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a pattern of this file")
}

/// Whether the screen or transition at `path` under `root` only reads. One that does not resolve does not.
pub fn only(factory: &ExecutionContextFactory, root: &str, path: &str) -> bool {
    let reads = Reads { factory, root };
    let bare = path.split(['?', '#']).next().unwrap_or(path);
    match reads.path(bare, DEPTH) {
        Ok(only) => only,
        Err(error) => {
            tracing::debug!("{bare} does not count as only reading: {error}");
            false
        }
    }
}

struct Reads<'a> {
    factory: &'a ExecutionContextFactory,
    root: &'a str,
}

impl Reads<'_> {
    fn path(&self, path: &str, depth: u32) -> Result<bool, Error> {
        if depth == 0 || !path.starts_with('/') || path.contains(['$', '{']) {
            return Ok(false);
        }
        let info = ScreenUrlInfo::parse(self.factory, self.root, path, 0)?;
        let Some(def) = info.path_defs.last() else {
            return Ok(false);
        };
        if let Some(name) = &info.target_transition_name {
            let screen = path
                .trim_end_matches('/')
                .rsplit_once('/')
                .map_or("", |(screen, _)| screen);
            let Some(transition) = def.transition(name, None) else {
                return Ok(false);
            };
            return self.transition(transition, screen, depth);
        }
        // with a path past the screen, or a file under it, it is no plain screen
        if !info.extra_path.is_empty() || info.file_resource.is_some() {
            return Ok(false);
        }
        for above in info.path_defs.iter().skip(OF_EVERY_PAGE) {
            for actions in [&above.always_actions, &above.pre_actions].into_iter().flatten() {
                if !self.node(&MNode::parse_text(&above.location, &actions.xml)?, path, depth)? {
                    return Ok(false);
                }
            }
        }
        self.screen(def, path, depth)
    }

    fn screen(&self, def: &ScreenDef, path: &str, depth: u32) -> Result<bool, Error> {
        if ["qvue", "qjs", "vue", "vuet"]
            .iter()
            .any(|mode| def.names_render_mode(mode))
        {
            return Ok(false);
        }
        self.children(&def.source.node()?, path, depth)
    }

    fn transition(&self, transition: &TransitionDef, screen: &str, depth: u32) -> Result<bool, Error> {
        if transition.read_only || transition.implicit == Implicit::ScreenDoc {
            return Ok(true);
        }
        if transition.implicit == Implicit::Actions {
            return self.path(screen, depth - 1);
        }
        if transition.actions_error.is_some()
            || transition.implicit != Implicit::None
            || !transition.conditional_responses.is_empty()
        {
            return Ok(false);
        }
        for actions in [&transition.service_actions, &transition.actions].into_iter().flatten() {
            if !self.node(&MNode::parse_text("transition", &actions.xml)?, screen, depth)? {
                return Ok(false);
            }
        }
        match transition.default_response.kind {
            ResponseKind::None => Ok(true),
            ResponseKind::Url => self.path(&join(screen, &transition.default_response.url), depth - 1),
            ResponseKind::ScreenLast | ResponseKind::ScreenLastNoParam => Ok(false),
        }
    }

    fn children(&self, node: &MNode, path: &str, depth: u32) -> Result<bool, Error> {
        for child in node.children() {
            if !NOT_RENDERED.iter().any(|name| child.has_name(name)) && !self.node(&child, path, depth)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn node(&self, node: &MNode, path: &str, depth: u32) -> Result<bool, Error> {
        let name = node.name();
        let attribute = |key: &str| node.attribute(key).unwrap_or_default();
        let only = match name.as_str() {
            _ if WRITES.contains(&name.as_str()) => false,
            "service-call" => reading_service(&attribute("name")) && !node.has_attribute("async"),
            // the text between the tags is looked at below; one in a file is not
            "script" => attribute("location").is_empty() && attribute("src").is_empty(),
            "render-mode" => node.children().iter().all(|text| {
                let modes = text.attribute("type").unwrap_or_default();
                let elsewhere = !modes.is_empty() && modes.split(',').all(|mode| OTHER_MODES.contains(&mode.trim()));
                elsewhere
                    || (!text.has_attribute("location") && text.with_text(|text| only_markup(text.unwrap_or_default())))
            }),
            "include-screen" | "section-include" | "widget-template-include" => {
                // a section is named beside its file, the others after its #
                return self.included(&attribute("location"), &attribute("name"), path, depth);
            }
            "dynamic-container" | "dynamic-options" => self.path(&join(path, &attribute("transition")), depth - 1)?,
            _ => true,
        };
        // why a screen does not count, for its author
        let not = |why: &str| {
            let at = node.source().map(|source| format!("{source:?}")).unwrap_or_default();
            tracing::debug!("{path} does not only read: {name} {} {why} {at}", attribute("name"));
            Ok(false)
        };
        if !only {
            return not("");
        }
        // the scripts of other files that it takes functions of
        let mut libraries = Vec::new();
        let mut asks = Vec::new();
        let mut scripts = true;
        node.for_each_attribute(|key, value| {
            if FIELD_ASKS.contains(&key) && !value.is_empty() {
                asks.push(value.to_string());
            }
            scripts = scripts && reading_script(value, &mut libraries);
        });
        if !scripts || !node.with_text(|text| reading_script(text.unwrap_or_default(), &mut libraries)) {
            return not("calls what may write");
        }
        // a form of another file that it extends has fields of its own
        let base = attribute("extends");
        if base.contains("://") && !self.included(&base, "", path, depth)? {
            return not(&base);
        }
        for library in libraries {
            if !self.library(&library, depth)? {
                return not(&library);
            }
        }
        for ask in asks {
            if !self.path(&join(path, &ask), depth - 1)? {
                return Ok(false);
            }
        }
        self.children(node, path, depth)
    }

    /// A script that another takes functions of, and those it takes its own of.
    fn library(&self, location: &str, depth: u32) -> Result<bool, Error> {
        if depth <= 1 {
            return Ok(false);
        }
        let mut more = Vec::new();
        if !reading_script(&self.factory.resource().location_text(location)?, &mut more) {
            return Ok(false);
        }
        for location in more {
            if !self.library(&location, depth - 1)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// A part of another file: a screen, or the element named after the `#` of a location.
    fn included(&self, location: &str, name: &str, path: &str, depth: u32) -> Result<bool, Error> {
        if depth <= 1 || location.is_empty() || location.contains("${") {
            return Ok(false);
        }
        let (file, part) = location.split_once('#').unwrap_or((location, name));
        let text = self.factory.resource().location_text(file)?;
        let node = MNode::parse_text(file, &text)?;
        let part = if part.is_empty() {
            Some(node)
        } else {
            named(&node, part)
        };
        part.map_or(Ok(false), |part| self.children(&part, path, depth - 1))
    }
}

/// The element of `node` named `part`.
fn named(node: &MNode, part: &str) -> Option<MNode> {
    if node.attribute_is("name", part) {
        return Some(node.clone());
    }
    node.children().iter().find_map(|child| named(child, part))
}

/// `relative` from the screen at `path`, as a screen's links are.
fn join(path: &str, relative: &str) -> String {
    let relative = relative.split(['?', '#']).next().unwrap_or(relative);
    match relative {
        "" | "." => path.to_string(),
        _ if relative.starts_with('/') => relative.to_string(),
        _ => format!("{}/{relative}", path.trim_end_matches('/')),
    }
}

/// A service whose verb, or whose definition, only reads.
fn reading_service(name: &str) -> bool {
    let tail = name.rsplit('.').next().unwrap_or(name);
    let verb = tail.split('#').next().unwrap_or(tail);
    ["get", "find", "search"].contains(&verb) || crate::service::define::find(name).is_some_and(|def| def.read_only)
}

/// Whether a text for the browser is only markup: plain elements and Quasar's, with no handler and nothing of its own.
fn only_markup(text: &str) -> bool {
    !HANDLER.is_match(text)
        && TAG.captures_iter(text).all(|tag| {
            let tag = tag.get(1).map_or("", |tag| tag.as_str());
            tag.starts_with("q-") || PLAIN_TAGS.contains(&tag)
        })
}

/// Whether a script or an expression only reads, by the names it uses. The other scripts it takes functions of are put in
/// `libraries`, to be looked at too.
fn reading_script(text: &str, libraries: &mut Vec<String>) -> bool {
    if text.is_empty() || !(text.contains("ec") || text.contains('(')) {
        return true;
    }
    let parts = EC
        .captures_iter(text)
        .all(|found| found.get(2).is_some_and(|part| EC_PARTS.contains(&part.as_str())));
    let services = SERVICE
        .captures_iter(text)
        .filter(|call| reading_service(call.get(1).map_or("", |name| name.as_str())) && call.get(3).is_none());
    let named: Vec<String> = (LIBRARY.captures_iter(text).filter_map(|call| call.get(1)))
        .map(|location| location.as_str().to_string())
        .collect();
    if !parts
        || services.count() != ANY_SERVICE.find_iter(text).count()
        || named.len() != ANY_LIBRARY.find_iter(text).count()
    {
        return false;
    }
    libraries.extend(named);
    // an answer to the request is no write
    !WRITING.is_match(&ANSWER.replace_all(text, "("))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a script calls decides: what is not known to read counts as writing.
    #[test]
    fn a_script_reads_when_all_it_calls_does() {
        for reads in [
            "",
            "list = ec.entity.find('x.Y').condition('a', b).useCache(true).list()",
            "const out = ec.service.sync().name('x.YServices.get#Z').parameter('a', 1).call()",
            "ec.web.sendJsonResponse(found.options)",
            "ec.message.addError('no'); rows.forEach((row) => names.push(row.name))",
        ] {
            assert!(reading_script(reads, &mut Vec::new()), "{reads}");
        }
        for writes in [
            "ec.entity.makeValue('x.Y').setAll(a).create()",
            "ec.service.sync().name('x.YServices.create#Z').call()",
            "ec.service.sync().name(which).call()",
            "ec.service.async().name('x.YServices.get#Z').call()",
            "ec.service.sync().name('create', 'x.Y').call()",
            "ec.user.setPreference('a', 'b')",
            "ec.resource.script(which).make()",
            "ec.llm.generate('x')",
            "const all = ec; all.entity",
            "ec['entity']",
            "note[how]()",
            "const save = row.create; save()",
            "ec.web.sessionAttributes.put('a', 1)",
        ] {
            assert!(!reading_script(writes, &mut Vec::new()), "{writes}");
        }
        let mut libraries = Vec::new();
        assert!(reading_script(
            "ec.resource.script('component://a/B.js').range(x)",
            &mut libraries
        ));
        assert_eq!(libraries, ["component://a/B.js"]);
        assert!(only_markup(
            r#"<q-chip dense class="text-${color}">${WebUtilities.encodeHtml(text)}</q-chip>"#
        ));
        for own in [
            r#"<q-btn @click="go"></q-btn>"#,
            r#"<span onclick="x()">a</span>"#,
            "<m-board></m-board>",
            "<script>x()</script>",
            r#"<div v-html="x"></div>"#,
        ] {
            assert!(!only_markup(own), "{own}");
        }
        assert_eq!(join("/apps/a/B", "../C?x=1"), "/apps/a/B/../C");
    }
}
