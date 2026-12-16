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
//! - **A screen** reads when it renders from its XML alone (no `qvue` or `qjs`, no `render-mode` text a browser gets, no
//!   inline script), its actions only read, and so does all it loads as it is drawn: its included screens, its dynamic
//!   containers, the options and values its fields ask for.
//! - **A transition** reads when it says so (`read-only`), or has no actions and goes to a screen that reads, or its
//!   actions only read.
//! - **Actions** read when they find, set and loop, and call services whose verb or definition only reads. A script
//!   reads when it uses `ec` for nothing else and calls nothing that writes by its name.
//!
//! The parents of a screen above its app are not looked at: their actions run with every page the user opens.

use std::sync::LazyLock;

use moqui_lib::error::Error;
use moqui_lib::node::MNode;
use regex::Regex;

use super::definition::{Implicit, ResponseKind, ScreenDef, TransitionDef};
use super::url::ScreenUrlInfo;
use crate::context::ExecutionContextFactory;

/// How deep a screen is followed into what it loads.
const DEPTH: u32 = 4;
/// The screens of a path above the app: the webroot and the apps root.
const ABOVE_APP: usize = 2;

/// Children of a screen that a render of it does not run.
const NOT_RENDERED: [&str; 8] = [
    "transition",
    "transition-include",
    "subscreens",
    "web-settings",
    "macro-template",
    "shell-providers",
    "parameter",
    "client-library",
];
/// Elements that write, run what is not known, or put something in the page that is not the framework's.
const WRITES: [&str; 14] = [
    // the shell notes the record of a screen as the user's latest, by a POST
    "context",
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
static ANY_SERVICE: LazyLock<Regex> = LazyLock::new(|| regex(r"\bec\s*\.\s*service\b"));
/// Names of what changes something, whatever it is called on.
static WRITING: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?x)\.\s*( create\w* | store | update\w* | delete\w* | remove(All|Preference)? | set(User)?Preference\w* | send\w* | publish\w* | write\w*
          | put(Text|Bytes|Stream|Object)\w* | execute\w* | run\w* | submit\w* | schedule\w* | commit\w* | login\w* | logout\w*
          | setAttribute | removeAttribute | setSequenced\w* | nextval | upload\w* | copy\w*To | move\w* | async | special | job )\s*\(
          | \b(import|require|eval|Function|fetch|setTimeout)\s*\( | \bsessionAttributes\b | \bec\s*\[",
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
        for above in info.path_defs.iter().skip(ABOVE_APP) {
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
            "service-call" => {
                reading_service(&attribute("name"))
                    && !node.has_attribute("async")
                    && !node.has_attribute("transaction")
            }
            // the text between the tags is looked at below; one in a file is not
            "script" => attribute("location").is_empty() && attribute("src").is_empty(),
            "render-mode" => node.children().iter().all(|text| {
                let modes = text.attribute("type").unwrap_or_default();
                !modes.is_empty() && modes.split(',').all(|mode| OTHER_MODES.contains(&mode.trim()))
            }),
            "include-screen" | "section-include" | "widget-template-include" => {
                // a section is named beside its file, the others after its #
                return self.included(&attribute("location"), &attribute("name"), path, depth);
            }
            "dynamic-container" | "dynamic-options" => self.path(&join(path, &attribute("transition")), depth - 1)?,
            _ => true,
        };
        if !only {
            return Ok(false);
        }
        let mut asks = Vec::new();
        let mut scripts = true;
        node.for_each_attribute(|key, value| {
            if FIELD_ASKS.contains(&key) && !value.is_empty() {
                asks.push(value.to_string());
            }
            scripts = scripts && reading_script(value);
        });
        if !scripts || !node.with_text(|text| reading_script(text.unwrap_or_default())) {
            return Ok(false);
        }
        for ask in asks {
            if !self.path(&join(path, &ask), depth - 1)? {
                return Ok(false);
            }
        }
        self.children(node, path, depth)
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

/// Whether a script or an expression only reads, by the names it uses.
fn reading_script(text: &str) -> bool {
    if text.is_empty() || !(text.contains("ec") || text.contains('(')) {
        return true;
    }
    let parts = EC
        .captures_iter(text)
        .all(|found| found.get(2).is_some_and(|part| EC_PARTS.contains(&part.as_str())));
    let services = SERVICE.captures_iter(text).filter(|call| {
        let noun = call.get(3).map(|noun| noun.as_str());
        reading_service(call.get(1).map_or("", |name| name.as_str())) && noun.is_none()
    });
    parts && services.count() == ANY_SERVICE.find_iter(text).count() && !WRITING.is_match(text)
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
            "ec.message.addError('no'); rows.forEach((row) => names.push(row.name))",
        ] {
            assert!(reading_script(reads), "{reads}");
        }
        for writes in [
            "ec.entity.makeValue('x.Y').setAll(a).create()",
            "ec.service.sync().name('x.YServices.create#Z').call()",
            "ec.service.sync().name(which).call()",
            "ec.service.async().name('x.YServices.get#Z').call()",
            "ec.service.sync().name('create', 'x.Y').call()",
            "ec.user.setPreference('a', 'b')",
            "ec.llm.generate('x')",
            "const all = ec; all.entity",
            "ec['entity']",
            "ec.web.sessionAttributes.put('a', 1)",
        ] {
            assert!(!reading_script(writes), "{writes}");
        }
        assert_eq!(join("/apps/a/B", "../C?x=1"), "/apps/a/B/../C");
    }
}
