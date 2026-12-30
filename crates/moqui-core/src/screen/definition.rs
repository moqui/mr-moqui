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

//! The screen definition: all of `mr-xml-screen.xsd`, parsed once per cached screen.
//!
//! `MNode` is `Rc`, so a cached definition holds XML text and plain fields and is `Send + Sync`.
//! Widget subtrees and forms stay as [`XmlFragment`] text. [`XmlFragment::node`] parses one back
//! into an `MNode` on the calling thread, which is how the macro walker reads them. A request that
//! only reads a fragment takes [`XmlFragment::shared_node`], the tree this thread parsed before.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use moqui_lib::node::MNode;

use super::cache::ScreenFacade;
use crate::context::{ComponentInfo, Error, ExecutionContextFactory};

/// Name of the context field a wrapped XML condition sets when it holds.
pub(crate) const CONDITION_FIELD: &str = "screenConditionResult";

const MAX_INCLUDE_DEPTH: usize = 8;

/// `text` parsed on this thread, the same tree for every reader of that text here, so a request that walks a cached
/// definition does not parse it again: [`MNode::parse_shared`]. Read the tree; never change it or append it to another.
///
/// # Errors
///
/// Returns an error when the text is not XML.
pub(crate) fn shared_parse(text: &str, location: &str) -> Result<MNode, Error> {
    MNode::parse_shared(location, text).map_err(Error::from)
}

/// A subtree as XML text.
#[derive(Clone, Debug)]
pub struct XmlFragment {
    text: Arc<str>,
}

impl XmlFragment {
    fn of(node: &MNode) -> Self {
        Self {
            text: Arc::from(node.write_string()),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Parse the fragment on this thread.
    ///
    /// # Errors
    ///
    /// Returns an error when the text is not XML.
    pub fn node(&self) -> Result<MNode, Error> {
        MNode::parse_text("screen-fragment", &self.text).map_err(Error::from)
    }

    /// The fragment as this thread parsed it before, to read and not to change: see [`shared_parse`].
    ///
    /// # Errors
    ///
    /// Returns an error when the text is not XML.
    pub fn shared_node(&self) -> Result<MNode, Error> {
        shared_parse(&self.text, "screen-fragment")
    }
}

/// `<actions>` XML that passed `script::check_actions`, with its prepared script (plans/archive/Profiling3.md W1). Run
/// it with [`Actions::run`].
#[derive(Clone, Debug)]
pub struct Actions {
    pub xml: Arc<str>,
    prepared: crate::script::PreparedActions,
    /// The out-maps of service-calls that a condition, a loop or an earlier return may skip ([`Actions::of_screen`]).
    skippable: Arc<[String]>,
}

/// The out-map names, but `context`, of the service-calls that `actions` may pass by: those below its elements, and those
/// after an element that holds a `return`.
fn skippable_out_maps(actions: &MNode) -> Vec<String> {
    fn collect(node: &MNode, passed_by: bool, out: &mut BTreeSet<String>) -> bool {
        if passed_by && node.name() == "service-call" {
            out.extend(
                node.attribute("out-map")
                    .filter(|name| !name.is_empty() && name != "context"),
            );
        }
        let mut returns = node.name() == "return";
        for child in node.children() {
            returns |= collect(&child, true, out);
        }
        returns
    }
    let mut out = BTreeSet::new();
    let mut returned = false;
    for child in actions.children() {
        returned |= collect(&child, returned, &mut out);
    }
    out.into_iter().collect()
}

impl Actions {
    /// The children of `node` as an `<actions>` element, whatever `node` is called.
    pub(super) fn from_node(node: &MNode, label: &str) -> Result<Self, Error> {
        let copy = node.deep_copy();
        copy.set_name("actions");
        Self::from_xml(copy.write_string(), label)
    }

    /// [`Actions::from_node`] for the actions of a screen or a section: a service-call's out-map is the screen's name, so
    /// what the request sent under one that the actions may pass by is no value of it. It is null from their start.
    pub(super) fn of_screen(node: &MNode, label: &str) -> Result<Self, Error> {
        let actions = Self::from_node(node, label)?;
        Ok(Self {
            skippable: skippable_out_maps(node).into(),
            ..actions
        })
    }

    pub(super) fn from_xml(xml: String, label: &str) -> Result<Self, Error> {
        crate::script::check_actions(&xml).map_err(|err| Error::new(format!("{label}: {}", err.message())))?;
        Ok(Self::of(xml))
    }

    /// Actions of `xml` as they are, checked or not.
    pub(super) fn of(xml: impl Into<Arc<str>>) -> Self {
        Self {
            xml: xml.into(),
            prepared: crate::script::PreparedActions::default(),
            skippable: Arc::default(),
        }
    }

    /// Run the actions in the thread's context, under the scope a service call holds
    /// ([`crate::context::ExecutionContext::keep_authz`]): a `disableAuthz()`, `disableEntityEca()` or `disableTarpit()`
    /// the block leaves on, by a throw or an early return, ends with it, and the rest of the render (later actions,
    /// subscreens, widget finds) runs with the state it had before (SEC-RTE-92).
    ///
    /// A proposed screen's actions run on the preview's allow-list host ([`crate::script::preview`], SEC-AI-102), and
    /// are skipped in a preview asked for inside a running script ([`crate::script::preview::skipped`]).
    pub fn run(&self) -> Result<(), Error> {
        if crate::script::preview::skipped() {
            return Ok(());
        }
        let _authz = crate::context::ExecutionContext::with_current(crate::context::ExecutionContext::keep_authz);
        let _preview = crate::script::preview::enter()?;
        for name in self.skippable.iter() {
            crate::script::drop_request_values(name, |_| Vec::new())?;
        }
        self.prepared.run(&self.xml, None)
    }

    /// [`Self::run`], and what a script of them returned; null when none did. Never a proposed screen's.
    pub(super) fn run_value(&self) -> Result<moqui_lib::object::Value, Error> {
        let _authz = crate::context::ExecutionContext::with_current(crate::context::ExecutionContext::keep_authz);
        self.prepared.run_value(&self.xml)
    }
}

/// A boolean test. An `expression` alone is a JavaScript expression. Any other XML condition
/// becomes actions that set [`CONDITION_FIELD`] when it holds.
#[derive(Clone, Debug)]
pub enum Condition {
    Expression(String),
    Wrapped(Actions),
}

impl Condition {
    fn from_attr(expression: &str, label: &str) -> Result<Self, Error> {
        crate::script::parse_js(expression)
            .map_err(|err| Error::new(format!("{label}: condition `{expression}`: {}", err.message())))?;
        Ok(Self::Expression(expression.to_string()))
    }

    /// `node` is a `condition` element.
    pub(crate) fn from_element(node: &MNode, label: &str) -> Result<Option<Self>, Error> {
        let children = node.children();
        if children.is_empty() {
            return Ok(None);
        }
        if let [only] = children.as_slice() {
            if only.has_name("expression") && only.children().is_empty() {
                let text = only.text().unwrap_or_default();
                if text.trim().is_empty() {
                    return Ok(None);
                }
                return Self::from_attr(text.trim(), label).map(Some);
            }
        }
        let inner: String = children.iter().map(MNode::write_string).collect();
        let xml = format!(
            "<actions><if><condition>{inner}</condition><then><set field=\"{CONDITION_FIELD}\" from=\"true\"/></then></if></actions>"
        );
        Actions::from_xml(xml, label).map(|actions| Some(Self::Wrapped(actions)))
    }
}

/// `require-authentication`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authentication {
    Required,
    Optional,
    AnonymousView,
    AnonymousAll,
}

impl Authentication {
    fn of(value: Option<String>) -> Self {
        match value.as_deref() {
            Some("false") => Self::Optional,
            Some("anonymous-view") => Self::AnonymousView,
            Some("anonymous-all") => Self::AnonymousAll,
            _ => Self::Required,
        }
    }
}

/// `parameter` and `path-parameter` source. `from` is an expression, `value` a string to expand.
#[derive(Clone, Debug)]
pub struct ParameterDef {
    pub name: String,
    pub required: bool,
    pub from: Option<String>,
    pub value: Option<String>,
    /// `required-on-write` of an app root's page parameter: the condition under which a write under the root has to name it
    /// ([`super::root_parameters`]). None or `false` asks for nothing.
    pub required_on_write: Option<String>,
}

impl ParameterDef {
    fn of(node: &MNode) -> Option<Self> {
        let name = node.attribute("name").filter(|text| !text.is_empty())?;
        Some(Self {
            name,
            required: node.attribute_is("required", "true"),
            from: node.attribute("from").filter(|text| !text.is_empty()),
            value: node.attribute("value").filter(|text| !text.is_empty()),
            required_on_write: node
                .attribute("required-on-write")
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty()),
        })
    }
}

fn parameters_of(parent: &MNode) -> Vec<ParameterDef> {
    parent
        .children_named("parameter")
        .iter()
        .filter_map(ParameterDef::of)
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResponseKind {
    None,
    Url,
    ScreenLast,
    ScreenLastNoParam,
}

/// `conditional-response`, `default-response`, or `error-response`.
#[derive(Clone, Debug)]
pub struct ResponseDef {
    pub kind: ResponseKind,
    pub url: String,
    /// `screen-path` or `plain`.
    pub url_type: String,
    pub condition: Option<Condition>,
    pub parameters: Vec<ParameterDef>,
    /// A JavaScript expression that gives a map of extra parameters.
    pub parameter_map: Option<String>,
    pub save_current_screen: bool,
    pub save_parameters: bool,
}

impl ResponseDef {
    fn of(node: &MNode, label: &str) -> Result<Self, Error> {
        let kind = node.with_attribute("type", |value| match value {
            Some("none") => ResponseKind::None,
            Some("screen-last") => ResponseKind::ScreenLast,
            Some("screen-last-noparam") => ResponseKind::ScreenLastNoParam,
            _ => ResponseKind::Url,
        });
        // a condition attribute (an expression), else a condition element, as a section's
        let condition = match node.attribute("condition").filter(|text| !text.is_empty()) {
            Some(expression) => Some(Condition::from_attr(&expression, &format!("{label} condition"))?),
            None => match node.first_named("condition") {
                Some(condition) => Condition::from_element(&condition, &format!("{label} condition"))?,
                None => None,
            },
        };
        let parameter_map = node.attribute("parameter-map").filter(|text| !text.is_empty());
        if let Some(expression) = &parameter_map {
            crate::script::parse_js(expression)
                .map_err(|err| Error::new(format!("{label}: parameter-map `{expression}`: {}", err.message())))?;
        }
        Ok(Self {
            kind,
            url: node.attribute("url").unwrap_or_default(),
            url_type: node
                .attribute("url-type")
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| "screen-path".to_string()),
            condition,
            parameters: parameters_of(node),
            parameter_map,
            save_current_screen: node.attribute_is("save-current-screen", "true"),
            save_parameters: node.attribute_is("save-parameters", "true"),
        })
    }

    fn none() -> Self {
        Self {
            kind: ResponseKind::None,
            url: String::new(),
            url_type: "screen-path".to_string(),
            condition: None,
            parameters: Vec::new(),
            parameter_map: None,
            save_current_screen: false,
            save_parameters: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct TransitionDef {
    pub name: String,
    /// Lowercase HTTP method, or `any`.
    pub method: String,
    /// The transition names its `method`. One that does not is `any` too, but takes only what links and forms send
    /// ([`Self::any_methods`]).
    pub method_declared: bool,
    /// Location of the screen the transition runs under. A `transition-include` takes the includer.
    pub screen_location: String,
    pub begin_transaction: bool,
    pub read_only: bool,
    /// `None` uses the webapp default.
    pub require_session_token: Option<bool>,
    pub authz_action: String,
    /// The transition names its `authz-action`; else a single service's action is used when it runs.
    pub authz_explicit: bool,
    pub parameters: Vec<ParameterDef>,
    pub path_parameters: Vec<String>,
    /// The transition reads the path names after its own (`allow-extra-path`), however many ([`Self::takes_path_names`]).
    pub allow_extra_path: bool,
    pub condition: Option<Condition>,
    /// The `service-call` shortcut, compiled on its own. Its script returns when the call leaves an
    /// error, and that return must not skip [`Self::actions`].
    pub service_actions: Option<Actions>,
    /// The transition's `<actions>`. They run even when there is already an error.
    pub actions: Option<Actions>,
    /// Set when either part did not compile. The screen still loads, and running the transition
    /// fails with this message before either part runs.
    pub actions_error: Option<String>,
    pub single_service: Option<String>,
    /// The `service-call` shortcut is a multi call when the request says `_isMulti=true`: written on it
    /// (`multi="parameter"`), or by default when a multi form of the screen posts to this transition (SEC-RTE-81).
    pub multi_parameter: bool,
    /// The names its `parameter`s with a `from` or `value` set, which a multi call's posted rows never replace
    /// (`pinned_names`, SEC-RTE-81).
    pub pinned_names: BTreeSet<String>,
    /// The names the in-maps and `field-map`s of its `service-call`s set, pinned as well where the posting form's fields
    /// are not known ([`in_map_pins`], SEC-RTE-81).
    pub in_map_pins: BTreeSet<String>,
    /// The shortcut with its `in-map` and `out-map` defaults, when it writes no `multi` and is not async: a screen
    /// that takes this transition by `transition-include` and has a multi form posting to it compiles it again as a
    /// multi call ([`Self::as_multi_target`]).
    defaultable_shortcut: Option<XmlFragment>,
    pub conditional_responses: Vec<ResponseDef>,
    pub default_response: ResponseDef,
    pub error_response: Option<ResponseDef>,
    /// The automatic transitions every screen has, as Java's `ScreenDefinition`: `actions` (the data of a server-static
    /// screen as JSON), `formSelectColumns`, `formSaveFind` and `screenDoc`; and `scanResolve`, which runs the resolver of
    /// a `scan-input` of the screen (`scan.rs`). A screen's own transition of the name wins.
    pub implicit: Implicit,
}

/// Which automatic transition a [`TransitionDef`] is, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Implicit {
    None,
    Actions,
    FormSelectColumns,
    FormSaveFind,
    ScreenDoc,
    ScanResolve,
}

/// The children as one `<actions>` script. An empty list is still a script: an `<actions>` element
/// with nothing in it is a transition that has actions.
fn compile_actions(children: Vec<MNode>, label: &str) -> Result<Actions, String> {
    let wrapper = MNode::new("actions");
    for child in children {
        wrapper.append_node(child);
    }
    Actions::from_xml(wrapper.write_string(), label).map_err(|err| err.message().to_string())
}

impl TransitionDef {
    /// The automatic transitions: `ActionsTransitionItem` runs the screen's data preparation on demand, and the
    /// saved find, column and screen document ones are `ScreenDefinition`'s other items. The saved find and column
    /// ones write rows, so they take only a POST with the session token (Java takes any method and no token). The scan
    /// resolver only reads: it takes any method, as a dynamic-options transition does (the terminal client asks for the
    /// options of its search drop-down with a GET), and a POST, which the browser clients send, must carry the session
    /// token (`csrf_rejected`).
    fn implicit(screen_location: &str, implicit: Implicit) -> Self {
        let (name, read_only, begin_transaction) = match implicit {
            Implicit::FormSelectColumns => ("formSelectColumns", false, true),
            Implicit::FormSaveFind => ("formSaveFind", false, true),
            Implicit::ScreenDoc => ("screenDoc", true, false),
            Implicit::ScanResolve => ("scanResolve", true, false),
            Implicit::Actions | Implicit::None => ("actions", true, true),
        };
        Self {
            name: name.to_string(),
            method: if read_only { "any" } else { "post" }.to_string(),
            method_declared: false,
            screen_location: screen_location.to_string(),
            begin_transaction,
            read_only,
            require_session_token: Some(!read_only || implicit == Implicit::ScanResolve),
            authz_action: "view".to_string(),
            authz_explicit: true,
            parameters: Vec::new(),
            path_parameters: Vec::new(),
            allow_extra_path: false,
            condition: None,
            service_actions: None,
            actions: None,
            actions_error: None,
            single_service: None,
            multi_parameter: false,
            pinned_names: BTreeSet::new(),
            in_map_pins: BTreeSet::new(),
            defaultable_shortcut: None,
            conditional_responses: Vec::new(),
            default_response: ResponseDef::none(),
            error_response: None,
            implicit,
        }
    }

    /// Whether a request may name `count` path names after the transition's: any number when it says it reads them
    /// (`allow-extra-path`), else one for each `path-parameter`, and one, a form of the screen, for the `actions` every
    /// screen has. Another is no page of the transition's: answered as if it were, a cache could take the answer for the
    /// file the path names (OWASP ASVS 14.2.5), and a rule or limit on the path would not match it (SEC-WEB-81).
    pub fn takes_path_names(&self, count: usize) -> bool {
        self.allow_extra_path
            || count
                <= self
                    .path_parameters
                    .len()
                    .max((self.implicit == Implicit::Actions).into())
    }

    /// The methods a transition of method `any` runs for: with `method="any"` written, as the REST transitions that
    /// dispatch by method have it, those of a REST call too, and with no method only what links and forms send, so a PUT,
    /// PATCH or DELETE is not a second way to run a form's action (OWASP ASVS 4.1.4; Java runs it for any method).
    pub fn any_methods(&self) -> &'static [&'static str] {
        if self.method_declared {
            &["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"]
        } else {
            &["GET", "HEAD", "POST"]
        }
    }

    /// Whether a request of `method` (lowercase, a HEAD as the GET it asks about) runs this transition.
    fn takes(&self, method: &str) -> bool {
        self.method == method
            || self.method == "any" && self.any_methods().iter().any(|name| name.eq_ignore_ascii_case(method))
    }

    /// Names of the `parameter` children marked required.
    pub fn required_parameters(&self) -> Vec<&str> {
        self.parameters
            .iter()
            .filter(|parameter| parameter.required)
            .map(|parameter| parameter.name.as_str())
            .collect()
    }

    /// The transition `node` of the screen at `screen_location`. `multi_targets` are the transitions a multi form of the
    /// screen posts to ([`multi_forms`]).
    fn of(node: &MNode, screen_location: &str, multi_targets: &BTreeSet<String>) -> Result<Self, Error> {
        let name = node.attribute("name").unwrap_or_default();
        let label = format!("{screen_location} transition {name}");
        let declared_method = node.attribute("method").filter(|text| !text.is_empty());
        let method_declared = declared_method.is_some();
        let method = declared_method.map_or_else(|| "any".to_string(), |text| text.to_ascii_lowercase());
        let mut single_service = None;
        let mut service_actions = None;
        let mut actions = None;
        let mut actions_error = None;
        let mut has_actions = false;
        let mut multi_parameter = false;
        let mut defaultable_shortcut = None;
        // The service-call shortcut defaults in-map and out-map as the Java screen does. Java also defaults `multi` to
        // `parameter`, which made any shortcut a multi call for a post with `_isMulti=true`, and a multi call took a
        // posted `<name>_0` in place of an id the screen pinned (SEC-RTE-81). Here the default is `parameter` only when
        // a multi form of the screen posts to this transition; elsewhere the shortcut is a multi call only by its own
        // `multi`. It is compiled apart from `<actions>`: the generated call returns on an error, and that return would
        // skip the actions if they were one script (ScreenDefinition.groovy).
        if let Some(call) = node.first_named("service-call") {
            has_actions = true;
            let call = call.deep_copy();
            // an async call gives no results, so it has no out-map to default (an out-map on one is refused)
            let async_call = call.has_attribute("async") && !call.attribute_is("async", "false");
            for (key, value) in [("in-map", "true"), ("out-map", "context")] {
                if (key != "out-map" || !async_call) && call.attribute(key).is_none_or(|text| text.is_empty()) {
                    call.set_attribute(key, value);
                }
            }
            let written = call.attribute("multi").filter(|text| !text.is_empty());
            let defaultable = written.is_none() && !call.attribute_is("async", "true");
            if defaultable {
                defaultable_shortcut = Some(XmlFragment::of(&call));
            }
            multi_parameter = written.as_deref() == Some("parameter") || (defaultable && multi_targets.contains(&name));
            single_service = call.attribute("name").filter(|text| !text.is_empty());
            match compile_shortcut(&call, defaultable && multi_parameter, &label) {
                Ok(compiled) => service_actions = Some(compiled),
                Err(message) => actions_error = Some(message),
            }
        }
        if let Some(actions_node) = node.first_named("actions") {
            has_actions = true;
            if actions_error.is_none() {
                let children = actions_node.children().iter().map(MNode::deep_copy).collect();
                match compile_actions(children, &label) {
                    Ok(compiled) => actions = Some(compiled),
                    Err(message) => {
                        actions_error = Some(message);
                        service_actions = None;
                    }
                }
            }
        }
        let condition = match node.first_named("condition") {
            Some(condition) => Condition::from_element(&condition, &format!("{label} condition"))?,
            None => None,
        };
        // A GET transition is a read: its parameters are on the URL and a link or another site may start it, so it is
        // read-only whatever its attribute says (Big-Reviews1 A2-4).
        let read_only = !has_actions || node.attribute_is("read-only", "true") || method == "get";
        let authz_explicit = node.attribute("authz-action").is_some_and(|text| !text.is_empty());
        let authz_action = match node.attribute("authz-action").filter(|text| !text.is_empty()) {
            Some(action) => action,
            None if read_only => "view".to_string(),
            None => "update".to_string(),
        };
        let conditional_responses = node
            .children_named("conditional-response")
            .iter()
            .map(|response| ResponseDef::of(response, &format!("{label} conditional-response")))
            .collect::<Result<Vec<_>, _>>()?;
        let default_response = match node.first_named("default-response") {
            Some(response) => ResponseDef::of(&response, &format!("{label} default-response"))?,
            None => ResponseDef::none(),
        };
        let error_response = match node.first_named("error-response") {
            Some(response) => Some(ResponseDef::of(&response, &format!("{label} error-response"))?),
            None => None,
        };
        Ok(Self {
            name,
            method,
            method_declared,
            screen_location: screen_location.to_string(),
            begin_transaction: !node.attribute_is("begin-transaction", "false"),
            read_only,
            require_session_token: flag(node.attribute("require-session-token")),
            authz_action,
            authz_explicit,
            parameters: parameters_of(node),
            path_parameters: node
                .children_named("path-parameter")
                .iter()
                .filter_map(|parameter| parameter.attribute("name"))
                .filter(|text| !text.is_empty())
                .collect(),
            allow_extra_path: node.attribute_is("allow-extra-path", "true"),
            condition,
            service_actions,
            actions,
            actions_error,
            single_service,
            multi_parameter,
            pinned_names: pinned_names(None, &parameters_of(node)),
            in_map_pins: in_map_pins(node),
            defaultable_shortcut,
            conditional_responses,
            default_response,
            error_response,
            implicit: Implicit::None,
        })
    }

    /// This transition, taken by `transition-include` into a screen with a multi form that posts to it: a shortcut that
    /// writes no `multi` becomes a multi call when the request says `_isMulti=true`, as one of the screen's own would.
    fn as_multi_target(&self) -> Result<Self, Error> {
        let mut out = self.clone();
        let Some(shortcut) = &self.defaultable_shortcut else {
            return Ok(out);
        };
        if self.multi_parameter || self.actions_error.is_some() {
            return Ok(out);
        }
        let label = format!("{} transition {}", self.screen_location, self.name);
        match compile_shortcut(&shortcut.node()?, true, &label) {
            Ok(compiled) => out.service_actions = Some(compiled),
            Err(message) => {
                out.actions_error = Some(message);
                out.service_actions = None;
                out.actions = None;
            }
        }
        out.multi_parameter = true;
        Ok(out)
    }
}

/// The shortcut `call` as its own script, with `multi="parameter"` when `multi` is set.
fn compile_shortcut(call: &MNode, multi: bool, label: &str) -> Result<Actions, String> {
    let call = call.deep_copy();
    if multi {
        call.set_attribute("multi", "parameter");
    }
    compile_actions(vec![call], label)
}

/// A multi form of the screen: the transition it posts to and the row fields it posts as `<name>_<N>`.
struct MultiForm {
    form: String,
    transition: String,
    /// None when the fields are not known here: a form that assembles them (`auto-fields-*`, `dynamic`, a `DbForm`)
    /// or extends a form that cannot be read.
    fields: Option<BTreeSet<String>>,
}

/// The multi forms of the screen, from its forms (its own, those of a `screen-extend` and those a `section-include`
/// brings): a `form-list` with `multi="true"` posts every row as `<name>_<N>` with `_isMulti=true`, and so does each
/// action `form-single` of a `row-selection` not in `list-mode`, the selected ids as `<parameter>_<N>`. A form that
/// `extends` another (of this screen, or `location#name` of another) takes the attributes, fields and row selection
/// it does not write from it, as the assembled form does (`form.rs`). A transition of these is the only one whose
/// `service-call` shortcut is a multi call by default, and a multi call there takes a row value only for these fields
/// (SEC-RTE-81).
fn multi_forms(
    facade: &ScreenFacade,
    factory: &ExecutionContextFactory,
    forms: &BTreeMap<String, FormDef>,
    depth: usize,
) -> Vec<MultiForm> {
    let mut out = Vec::new();
    for form in forms.values().filter(|form| form.list) {
        let says = |word: &str| {
            std::iter::once(&form.node)
                .chain(&form.extensions)
                .any(|f| f.text().contains(word))
        };
        if form.extends.is_none() && !says("multi") && !says("row-selection") {
            continue;
        }
        let chain = FormChain::of(facade, factory, forms, form, depth);
        if chain.attribute("multi").as_deref() == Some("true") {
            if let Some(transition) = chain.attribute("transition") {
                out.push(MultiForm {
                    form: form.name.clone(),
                    transition,
                    fields: chain.fields(),
                });
            }
        }
        for selection in chain.row_selections() {
            if selection.attribute_is("list-mode", "true") {
                continue;
            }
            let id = selection
                .attribute("parameter")
                .filter(|text| !text.is_empty())
                .or_else(|| selection.attribute("id-field"))
                .unwrap_or_default();
            for action in selection.children_named("action") {
                for single in action.children_named("form-single") {
                    if let Some(transition) = single.attribute("transition").filter(|text| !text.is_empty()) {
                        out.push(MultiForm {
                            form: single.attribute("name").unwrap_or_default(),
                            transition,
                            fields: Some(BTreeSet::from([id.clone()])),
                        });
                    }
                }
            }
        }
    }
    out
}

/// A form's elements level by level: its own with its `screen-extend` ones after them, then those of the form it
/// extends, and so on.
#[derive(Default)]
struct FormChain {
    levels: Vec<Vec<MNode>>,
    /// A level could not be read, or assembles its fields: the fields are not known.
    open: bool,
}

impl FormChain {
    fn of(
        facade: &ScreenFacade,
        factory: &ExecutionContextFactory,
        forms: &BTreeMap<String, FormDef>,
        form: &FormDef,
        depth: usize,
    ) -> Self {
        let mut chain = Self::default();
        // the screen whose forms a base name is looked up in, when it is not this one
        let mut other: Option<Arc<ScreenDef>> = None;
        let mut next = Some(form.clone());
        while let Some(form) = next.take() {
            let mut nodes = Vec::new();
            for fragment in std::iter::once(&form.node).chain(&form.extensions) {
                match fragment.node() {
                    Ok(node) => nodes.push(node),
                    Err(err) => {
                        tracing::error!("form {} not read for its multi transition: {err}", form.name);
                        chain.open = true;
                    }
                }
            }
            chain.open |= form.dynamic;
            chain.levels.push(nodes);
            let Some(extends) = form.extends.as_deref().filter(|text| !text.is_empty()) else {
                break;
            };
            if chain.levels.len() > MAX_INCLUDE_DEPTH || extends.contains("${") || extends.contains("DbForm#") {
                chain.open = true;
                break;
            }
            let (location, name) = extends.split_once('#').unwrap_or(("", extends));
            if !location.is_empty() {
                match facade.screen_def_at(factory, location, depth + 1) {
                    Ok(def) => other = Some(def),
                    Err(err) => {
                        tracing::warn!(
                            "form {} extends {extends}, which was not read for its multi transition: {err}",
                            form.name
                        );
                        chain.open = true;
                        break;
                    }
                }
            }
            next = match &other {
                Some(def) => def.forms.get(name).cloned(),
                None => forms.get(name).cloned(),
            };
            chain.open |= next.is_none();
        }
        chain
    }

    /// `attribute` as the last element of the first level that writes it.
    fn attribute(&self, attribute: &str) -> Option<String> {
        self.levels.iter().find_map(|level| {
            level
                .iter()
                .filter_map(|node| node.attribute(attribute).filter(|text| !text.is_empty()))
                .next_back()
        })
    }

    /// The `row-selection` elements of the first level that has one.
    fn row_selections(&self) -> Vec<MNode> {
        self.levels
            .iter()
            .map(|level| {
                level
                    .iter()
                    .flat_map(|node| node.children_named("row-selection"))
                    .collect::<Vec<_>>()
            })
            .find(|selections| !selections.is_empty())
            .unwrap_or_default()
    }

    /// The names of the `field` elements of every level; None when they are not known.
    fn fields(&self) -> Option<BTreeSet<String>> {
        let assembles = |node: &MNode| {
            node.children().iter().any(|child| {
                matches!(
                    &*child.name_rc(),
                    "auto-fields-service" | "auto-fields-entity" | super::custom_fields::ELEMENT
                )
            })
        };
        if self.open || self.levels.iter().flatten().any(assembles) {
            return None;
        }
        let fields = self
            .levels
            .iter()
            .flatten()
            .flat_map(|node| node.children_named("field"))
            .filter_map(|field| field.attribute("name").filter(|text| !text.is_empty()))
            .collect();
        Some(fields)
    }
}

/// The names the `service-call`s of a transition set themselves: each `field-map`'s `field-name`, and each key of an
/// object literal in an `in-map` (`{userId: ec.user.userId}`, `Object.assign({}, context, {userId})`). Where no
/// multi form's fields say which names are row fields, a multi call keeps these plain values (SEC-RTE-81).
fn in_map_pins(transition: &MNode) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut stack = transition.children();
    while let Some(node) = stack.pop() {
        if node.has_name("service-call") {
            if let Some(in_map) = node.attribute("in-map") {
                names.extend(object_literal_keys(&in_map));
            }
            for field in node.children_named("field-map") {
                if let Some(name) = field.attribute("field-name").filter(|text| !text.is_empty()) {
                    names.insert(name);
                }
            }
        }
        stack.extend(node.children());
    }
    names
}

/// The keys of the object literals in an expression: a name (or quoted name) after `{` or `,`, followed by `:`, or by
/// `,` or `}` as a shorthand key. An over-read (a `, x:` in a string) only keeps a plain value.
fn object_literal_keys(text: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let chars: Vec<char> = text.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        if chars[at] != '{' && chars[at] != ',' {
            at += 1;
            continue;
        }
        let mut next = at + 1;
        while next < chars.len() && chars[next].is_whitespace() {
            next += 1;
        }
        let quote = chars.get(next).copied().filter(|ch| *ch == '\'' || *ch == '"');
        let start = if quote.is_some() { next + 1 } else { next };
        let mut end = start;
        while end < chars.len() && (chars[end].is_alphanumeric() || chars[end] == '_' || chars[end] == '$') {
            end += 1;
        }
        let mut after = end;
        if let Some(quote) = quote {
            if chars.get(after) != Some(&quote) {
                at += 1;
                continue;
            }
            after += 1;
        }
        while after < chars.len() && chars[after].is_whitespace() {
            after += 1;
        }
        let key: String = chars[start..end].iter().collect();
        let keyed = matches!(chars.get(after), Some(':'))
            || (quote.is_none() && matches!(chars.get(after), Some(',') | Some('}')));
        if !key.is_empty() && !key.starts_with(|ch: char| ch.is_ascii_digit()) && keyed {
            keys.insert(key);
        }
        at += 1;
    }
    keys
}

/// The names a screen or transition sets apart from the request, which a multi call's posted rows never replace
/// (SEC-RTE-81): the `field` of each `set` in `actions` (a screen's always-actions) and each `parameter` with a `from` or
/// a `value`. A name a `script` assigns is not seen.
fn pinned_names(actions: Option<&MNode>, parameters: &[ParameterDef]) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = parameters
        .iter()
        .filter(|parameter| parameter.from.is_some() || parameter.value.is_some())
        .map(|parameter| parameter.name.clone())
        .collect();
    if let Some(actions) = actions {
        let mut stack = actions.children();
        while let Some(node) = stack.pop() {
            if node.has_name("set") {
                if let Some(field) = node.attribute("field") {
                    let name = field.split(['.', '[', '?', ' ']).next().unwrap_or_default();
                    if !name.is_empty() {
                        names.insert(name.to_string());
                    }
                }
            }
            stack.extend(node.children());
        }
    }
    names
}

#[derive(Clone, Debug)]
pub struct SubscreensItem {
    pub name: String,
    pub location: String,
    pub menu_title: String,
    pub menu_index: Option<i64>,
    /// `menu-group`, else the target screen's `default-menu-group`: the caption its run of menu items is drawn under.
    /// Empty for none.
    pub menu_group: String,
    /// False when `menu-include` is `false`. An expression leaves it true and is kept in `menu_include_when`.
    pub menu_include: bool,
    /// A `menu-include` other than `true` or `false`: a JavaScript expression run when the menu is built, in the same
    /// context as `disable_when`; false leaves the item out of the menu ([`Self::in_menu`]).
    pub menu_include_when: Option<String>,
    pub no_sub_path: bool,
    /// A JavaScript expression run when the menu is built.
    pub disable_when: Option<String>,
    /// From a `SubscreensItem` row: only members of this group see the item.
    pub user_group_id: Option<String>,
    /// How it is mounted, for the screen builder's tree (plans/archive/design-dev-aide.md 11.1): `directory` (a file in the
    /// directory named like the parent), `item <file>:<line>` (a `subscreens-item` of the parent), `conf <file>:<line>`
    /// (a `screen-facade` mount) or `row` (a `SubscreensItem` row).
    pub mounted_by: String,
}

impl SubscreensItem {
    /// `isValidInCurrentContext`: an item limited to a user group is there only for its members.
    pub fn is_valid_in_current_context(&self) -> bool {
        match self.user_group_id.as_deref() {
            None | Some("") | Some("ALL_USERS") => true,
            Some(group) => crate::user::current_user_groups().is_ok_and(|groups| groups.contains(group)),
        }
    }

    /// Whether the item shows in a menu: `menu-include="false"` leaves it out, and an expression is run in the current
    /// context. This is not the user group ([`Self::is_valid_in_current_context`]) or the authorization.
    ///
    /// # Errors
    ///
    /// Returns the error of a `menu-include` expression that does not run.
    pub fn in_menu(&self) -> Result<bool, Error> {
        if !self.menu_include {
            return Ok(false);
        }
        match &self.menu_include_when {
            Some(expression) => crate::script::eval_condition(expression),
            None => Ok(true),
        }
    }
}

/// A `menu-include` (or `default-menu-include`) value of the item `at` (its file and line): `false` is left out, empty or
/// `true` is in (in any case), and anything else is an expression run per request. The literals take no script.
///
/// An expression is parsed here, once per load of the screen: one that does not parse is logged naming `at` and the item
/// is left out, rather than failing at every request. A near-literal (`Y`, `no`, `on`, `0`...) is logged as a warning and
/// taken for what it says, since as JavaScript it would name a variable.
fn menu_include_of(value: Option<&str>, at: &str) -> (bool, Option<String>) {
    let Some(text) = value.map(str::trim).filter(|text| !text.is_empty()) else {
        return (true, None);
    };
    let lower = text.to_ascii_lowercase();
    match lower.as_str() {
        "true" => return (true, None),
        "false" => return (false, None),
        "y" | "yes" | "on" | "1" | "n" | "no" | "off" | "0" => {
            let include = matches!(lower.as_str(), "y" | "yes" | "on" | "1");
            tracing::warn!("{at}: menu-include=\"{text}\" is not true, false or an expression; taken as {include}");
            return (include, None);
        }
        _ => {}
    }
    if let Err(err) = crate::script::parse_js(text) {
        tracing::error!(
            "{at}: menu-include `{text}` is not a JavaScript expression, so the item is left out of the menu: {}",
            err.message()
        );
        return (false, None);
    }
    (true, Some(text.to_string()))
}

/// Whether `location` names another server (`http`, `https`, `ftp`, `ftps`): no screen definition is read from one. The
/// scheme is read as the resource facade reads it (before the first `:`, so `http:host/x.xml` is one), in any case.
pub(crate) fn remote_location(location: &str) -> bool {
    let scheme = crate::context::scheme_of(location.trim_start()).to_ascii_lowercase();
    matches!(scheme.as_str(), "http" | "https" | "ftp" | "ftps")
}

#[derive(Clone, Debug, Default)]
pub struct Subscreens {
    pub default_item: Option<String>,
    pub always_use_full_path: bool,
    /// `(condition expression, item name)` in document order.
    pub conditional_defaults: Vec<(String, String)>,
    /// In the order the sources add them. A later source replaces an item of the same name.
    pub items: Vec<SubscreensItem>,
    /// Indexes of `items` in menu order, sorted once.
    order: std::sync::OnceLock<Vec<usize>>,
}

impl Subscreens {
    pub fn get(&self, name: &str) -> Option<&SubscreensItem> {
        self.items.iter().find(|item| item.name == name)
    }

    /// Menu order: items with an index first by index, then by upper-case title.
    pub fn sorted(&self) -> Vec<&SubscreensItem> {
        let order = self.order.get_or_init(|| {
            let titles: Vec<String> = self.items.iter().map(|item| item.menu_title.to_uppercase()).collect();
            let mut order: Vec<usize> = (0..self.items.len()).collect();
            order.sort_by(|&left, &right| {
                let by_index = match (self.items[left].menu_index, self.items[right].menu_index) {
                    (None, Some(_)) => std::cmp::Ordering::Less,
                    (Some(_), None) => std::cmp::Ordering::Greater,
                    (Some(a), Some(b)) => a.cmp(&b),
                    (None, None) => std::cmp::Ordering::Equal,
                };
                by_index.then_with(|| titles[left].cmp(&titles[right]))
            });
            order
        });
        order.iter().map(|&index| &self.items[index]).collect()
    }

    fn put(&mut self, item: SubscreensItem) {
        self.order = std::sync::OnceLock::new();
        match self.items.iter_mut().find(|existing| existing.name == item.name) {
            Some(existing) => *existing = item,
            None => self.items.push(item),
        }
    }
}

#[derive(Clone, Debug)]
pub enum SectionKind {
    Section,
    Iterate {
        list: String,
        entry: String,
        key: Option<String>,
        paginate: bool,
    },
    /// A `section-include` whose name or location holds `${`, so it is resolved when rendered.
    Include {
        location: String,
        name: String,
    },
}

/// The screen's own root section, a `section`, or a `section-iterate`.
#[derive(Clone, Debug)]
pub struct SectionDef {
    pub name: String,
    pub kind: SectionKind,
    pub condition: Option<Condition>,
    pub actions: Option<Actions>,
    /// The `client-context` of its `actions`: names its server-static package always sends ([`client_context_names`]).
    pub client_context: Vec<String>,
    pub widgets: Option<XmlFragment>,
    pub fail_widgets: Option<XmlFragment>,
}

impl SectionDef {
    fn of(node: &MNode, name: &str, label: &str) -> Result<Self, Error> {
        let kind = match &*node.name_rc() {
            "section-iterate" => SectionKind::Iterate {
                list: node.attribute("list").unwrap_or_default(),
                entry: node.attribute("entry").unwrap_or_default(),
                key: node.attribute("key").filter(|text| !text.is_empty()),
                paginate: node.attribute_is("paginate", "true"),
            },
            _ => SectionKind::Section,
        };
        let mut condition = match node.attribute("condition").filter(|text| !text.is_empty()) {
            Some(expression) => Some(Condition::from_attr(&expression, label)?),
            None => None,
        };
        if condition.is_none() {
            if let Some(element) = node.first_named("condition") {
                condition = Condition::from_element(&element, label)?;
            }
        }
        let element = node.first_named("actions");
        let actions = match &element {
            Some(actions) => Some(Actions::of_screen(actions, &format!("{label} actions"))?),
            None => None,
        };
        Ok(Self {
            name: name.to_string(),
            kind,
            condition,
            actions,
            client_context: client_context_of(element.as_ref()),
            widgets: node.first_named("widgets").as_ref().map(XmlFragment::of),
            fail_widgets: node.first_named("fail-widgets").as_ref().map(XmlFragment::of),
        })
    }
}

/// The names of a `client-context` attribute, comma or space separated: the context names a server-static screen's
/// actions package sends whether or not its template reads them (plans/archive/Security-Review-Medium.md SEC-RTE-02).
pub fn client_context_names(text: &str) -> Vec<String> {
    text.split(|ch: char| ch == ',' || ch.is_whitespace())
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

/// The `client-context` names of an actions element (`always-actions`, `pre-actions`, `actions`, `row-actions`).
pub(crate) fn client_context_of(element: Option<&MNode>) -> Vec<String> {
    element
        .and_then(|element| element.attribute("client-context"))
        .map(|text| client_context_names(&text))
        .unwrap_or_default()
}

#[derive(Clone, Debug)]
pub struct FormDef {
    pub name: String,
    pub list: bool,
    /// `dynamic="true"`: assembled from the context each time it renders.
    pub dynamic: bool,
    pub node: XmlFragment,
    /// Same-named forms from `screen-extend` files, in the order they were found.
    pub extensions: Vec<XmlFragment>,
    /// The source form's `extends`, as written.
    pub extends: Option<String>,
    /// The source form's `saved-finds="true"`.
    pub saved_finds: bool,
    /// What the form's saved finds are keyed by when it is dynamic.
    pub find_key: super::saved_finds::FindKeySource,
}

#[derive(Clone, Debug)]
pub struct TreeDef {
    pub name: String,
    pub node: XmlFragment,
}

#[derive(Clone, Debug, Default)]
pub struct WebSettings {
    pub allow_web_request: bool,
    pub require_encryption: bool,
    pub mime_type: Option<String>,
    pub character_encoding: Option<String>,
}

/// A file a definition was read from, to check whether the cached copy is still current.
#[derive(Clone, Debug)]
pub struct Source {
    pub location: String,
    pub modified: Option<i64>,
}

impl Source {
    /// The location with its modified time now. A directory counts, so a file added to it is seen.
    pub(super) fn of(factory: &ExecutionContextFactory, location: &str) -> Self {
        let modified = factory
            .resource()
            .get(location)
            .ok()
            .filter(|resource| resource.exists())
            .and_then(|resource| resource.last_modified());
        Self {
            location: location.to_string(),
            modified,
        }
    }

    /// Whether the location still has the modified time it had when read.
    pub(super) fn is_current(&self, factory: &ExecutionContextFactory) -> bool {
        match factory.resource().get(&self.location) {
            Ok(resource) => resource.exists() && resource.last_modified() == self.modified,
            Err(_) => false,
        }
    }
}

#[derive(Debug)]
pub struct ScreenDef {
    pub location: String,
    /// The file name up to the first dot.
    pub screen_name: String,
    pub authentication: Authentication,
    pub standalone: bool,
    pub allow_extra_path: bool,
    pub begin_transaction: bool,
    pub transaction_timeout: Option<i64>,
    pub include_child_content: bool,
    pub history: bool,
    pub track_artifact_hit: bool,
    pub login_path: Option<String>,
    pub default_menu_title: String,
    /// `description`: what the screen is for, which an agent's search shows beside its title.
    pub description: Option<String>,
    pub default_menu_index: Option<i64>,
    pub menu_image: Option<String>,
    pub menu_image_type: String,
    pub screen_theme_type: String,
    /// `density`: `handheld`, or None for the user's density preference. The screens below inherit it in the shell.
    pub density: Option<String>,
    /// After a save answered with this screen again the client draws what changed in the page it shows, and does not make the
    /// page anew: every screen, but for one with `update-in-place="false"` and one that is server-static for qvt, whose
    /// template does not have the values.
    pub update_in_place: bool,
    /// `ai-opt-out`: an agent's render shows a placeholder in place of the screen's widgets (design-people PE-21); the
    /// root unit's `screen` element carries it to the mode macros.
    pub ai_opt_out: bool,
    /// `all`, or the render modes this screen supports.
    pub render_modes: Vec<String>,
    /// The `location` of each `render-mode` `text` in the screen's widgets that names a file (not an expression): the
    /// screen's sources in those modes, which are never sent as static files ([`super::static_files::file_under`]).
    pub text_locations: Vec<String>,
    pub server_static: Vec<String>,
    /// `server_static` is `all` because the widgets are only the subscreens placeholders, not because the screen says so.
    pub server_static_auto: bool,
    pub web: WebSettings,
    /// `macro-template` by render mode type.
    pub macro_templates: BTreeMap<String, String>,
    pub parameters: Vec<ParameterDef>,
    pub always_actions: Option<Actions>,
    pub pre_actions: Option<Actions>,
    /// The `client-context` names of the `always-actions` and the `pre-actions`, which this screen's server-static
    /// package always sends. The root actions' and each section's are on its [`SectionDef`].
    pub always_client_context: Vec<String>,
    pub pre_client_context: Vec<String>,
    pub transitions: Vec<TransitionDef>,
    /// The transitions a multi form of the screen posts to, with the row fields those forms post (None when a form's
    /// fields are not known here): a multi call a transition makes takes a posted `<name>_<N>` only for these
    /// ([`multi_forms`], SEC-RTE-81).
    pub multi_rows: BTreeMap<String, Option<BTreeSet<String>>>,
    /// The names the screen sets apart from the request, which a multi call's posted rows never replace: its
    /// always-actions `set` fields and its `parameter`s with a `from` or `value` (`pinned_names`, SEC-RTE-81).
    pub pinned_names: BTreeSet<String>,
    pub subscreens: Subscreens,
    pub root: SectionDef,
    /// `section`, `section-iterate`, and resolved `section-include` by name, from the whole screen.
    pub sections: BTreeMap<String, SectionDef>,
    pub forms: BTreeMap<String, FormDef>,
    pub trees: BTreeMap<String, TreeDef>,
    pub has_tab_menu: bool,
    /// The `shell-providers` of an app root, for the shell data (`shell.rs`).
    pub shell_providers: Option<super::shell::ShellProviders>,
    /// The declared `ext-action` and `ext-panel` items (`ext.rs`), after `screen-extend`.
    pub ext_items: super::ext::ExtItems,
    /// `agent-skill` and the `agent-tool`s, its own and the included ones (`agent_tools.rs`), after `screen-extend`.
    pub agent_skill: Option<super::agent_tools::AgentSkill>,
    pub agent_tools: Vec<super::agent_tools::AgentTool>,
    /// The tools left out of `agent_tools`, each with why.
    pub agent_tool_errors: Vec<String>,
    /// Component-qualified library IDs by client render mode, in declaration order.
    client_libraries: BTreeMap<String, Vec<String>>,
    /// The merged screen XML, after `screen-extend`.
    pub source: XmlFragment,
    pub sources: Vec<Source>,
    /// The screen, or a screen-extend of it, stands at a preview's proposed text ([`super::overlay`]): while it renders
    /// (its actions, widgets, forms, trees and transitions) authorization is required and no script disables it
    /// ([`super::proposed_running`], plans/archive/Security-Review-Low.md SEC-AI-102). A definition built under an overlay is
    /// never cached, so it reaches no other render.
    pub proposed: bool,
    /// When the sources were last found current, in epoch milliseconds.
    pub(super) checked_at: std::sync::atomic::AtomicI64,
    /// The screen configuration data generation the `SubscreensItem` rows were read at.
    pub(super) config_generation: u64,
    /// Render code and assembled forms made while rendering. They live as long as this definition.
    pub(super) generated: super::generate::Generated,
}

fn client_libraries(node: &MNode, location: &str) -> Result<BTreeMap<String, Vec<String>>, Error> {
    let mut by_mode = BTreeMap::<String, Vec<String>>::new();
    let valid = |part: &str| {
        part.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    };
    for declaration in node.children_named("client-library") {
        let mode = declaration.attribute("render-mode").unwrap_or_default();
        let id = declaration.attribute("library").unwrap_or_default();
        if mode.is_empty()
            || !id
                .split_once('/')
                .is_some_and(|(component, name)| valid(component) && valid(name))
        {
            return Err(Error::new(format!(
                "{location}: invalid client library {id} for render mode {mode}"
            )));
        }
        let ids = by_mode.entry(mode).or_default();
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(by_mode)
}

impl ScreenDef {
    /// The assets this renderer should load before using the screen.
    pub fn client_libraries(&self, mode: &str) -> &[String] {
        self.client_libraries.get(mode).map(Vec::as_slice).unwrap_or_default()
    }

    #[cfg(test)]
    pub(super) fn generated(&self) -> &super::generate::Generated {
        &self.generated
    }
}

/// The `config_generation` of a definition whose `SubscreensItem` rows could not be read. No count reaches it, so the
/// definition is never current.
pub(super) const STALE_GENERATION: u64 = u64::MAX;

/// Whether a failed read of the screen configuration entity `name` only means this database has none: the entity is
/// not defined, or its table is not there, as in a bare test factory. Any other failure is not "no rows".
pub(super) fn screen_entity_absent(entity: &crate::entity::EntityFacade, name: &str) -> bool {
    !crate::entity::info::is_entity_defined(entity, name) || matches!(entity.table_exists(name), Ok(false))
}

/// The count of screen configuration writes of the factory's database (0 with none installed), with the conf
/// generation in its high bits: a `SubscreensItem` write or a conf reload (its mounts, plans/archive/Component-Deploy.md) makes
/// every definition and `//` path read before it stale, also in production where the files are not checked.
pub(super) fn screen_config_generation(factory: &ExecutionContextFactory) -> u64 {
    let rows = factory
        .entity()
        .map_or(0, |facade| crate::entity::screen_config_generation(&facade));
    rows.wrapping_add(factory.conf_generation() << 40)
}

impl ScreenDef {
    pub fn parameter(&self, name: &str) -> Option<&ParameterDef> {
        self.parameters.iter().find(|parameter| parameter.name == name)
    }

    pub fn has_transition(&self, name: &str) -> bool {
        self.transitions.iter().any(|transition| transition.name == name)
    }

    /// A transition by name for an HTTP method. A method-specific transition wins over `any`. With no method, as for a
    /// link, `any` comes first, then `get`, then the first declared; Java finds none there (Parity-Diffs P7-11). A HEAD
    /// asks for the head of a GET's answer (RFC 9110 9.3.2), so it finds what the GET would.
    pub fn transition(&self, name: &str, method: Option<&str>) -> Option<&TransitionDef> {
        let mut method = method.map(str::to_ascii_lowercase).unwrap_or_default();
        if method == "head" {
            method = "get".to_string();
        }
        self.transitions
            .iter()
            .find(|item| item.name == name && !method.is_empty() && item.method == method)
            .or_else(|| {
                self.transitions.iter().find(|item| {
                    item.name == name && item.method == "any" && (method.is_empty() || item.takes(&method))
                })
            })
            .or_else(|| {
                self.transitions
                    .iter()
                    .find(|item| item.name == name && method.is_empty() && item.method == "get")
            })
            .or_else(|| {
                self.transitions
                    .iter()
                    .find(|item| item.name == name && method.is_empty())
            })
            .or_else(|| {
                // As Java: a transition name is also a regular expression the whole name may match, first match wins,
                // for a request that has a method.
                if method.is_empty() {
                    return None;
                }
                self.transitions.iter().find(|item| {
                    item.takes(&method)
                        && item.name.contains(['[', '(', '*', '+', '?', '|', '\\', '.', '{'])
                        && moqui_lib::object::regex_full_match(name, &item.name).unwrap_or(false)
                })
            })
    }

    pub fn is_server_static(&self, render_mode: &str) -> bool {
        self.server_static
            .iter()
            .any(|mode| mode == "all" || mode == render_mode)
    }

    /// Whether `render_mode` is allowed. `html-print` also answers to `xsl-fo`.
    pub fn allows_render_mode(&self, render_mode: &str) -> bool {
        self.render_modes
            .iter()
            .any(|mode| mode == "all" || mode == render_mode || (mode == "xsl-fo" && render_mode == "html-print"))
    }

    /// Whether `render-modes` names `render_mode` itself, not through `all`: then a `<name>.<mode>` file beside the
    /// screen is its source in that mode, which the screen renders, not a static file ([`super::static_files::file_under`]).
    pub fn names_render_mode(&self, render_mode: &str) -> bool {
        let mode = super::cache::canonical_render_mode(render_mode);
        self.render_modes
            .iter()
            .any(|named| super::cache::canonical_render_mode(named) == mode)
    }

    pub fn macro_template_location(&self, render_mode: &str) -> Option<&str> {
        self.macro_templates.get(render_mode).map(String::as_str)
    }

    /// The whole merged screen as an `MNode`, parsed on this thread.
    ///
    /// # Errors
    ///
    /// Returns an error when the stored XML does not parse.
    pub fn screen_node(&self) -> Result<MNode, Error> {
        self.source.node()
    }

    /// Load `location`. `facade` serves `transition-include` and `section-include` targets.
    pub(super) fn load(
        facade: &ScreenFacade,
        factory: &ExecutionContextFactory,
        location: &str,
        depth: usize,
    ) -> Result<Self, Error> {
        if depth > MAX_INCLUDE_DEPTH {
            return Err(Error::new(format!(
                "screen includes are nested too deeply at {location}"
            )));
        }
        // a screen holds actions, so its text is code: never fetched from another server (SEC-SCR-11)
        if remote_location(location) {
            return Err(Error::new(format!(
                "screen {location} is not loaded: a screen is read from this server's files or database, not from \
                 another server"
            )));
        }
        let resource = factory.resource().get(location)?;
        // the overlay's text stands at its location for this render, whether a file is there or not (F14)
        let overlaid = super::overlay::text_of(location);
        if overlaid.is_none() && !resource.exists() {
            return Err(Error::of_kind(
                crate::context::ErrorKind::NotFound,
                format!("screen not found: {location}"),
            ));
        }
        let mut sources = vec![Source {
            location: location.to_string(),
            modified: resource.last_modified(),
        }];
        let node = match overlaid {
            Some(text) => MNode::parse_text(location, &text),
            None => MNode::parse_text(location, &resource.read_text()?),
        }
        .map_err(Error::from)?;
        if !node.has_name("screen") {
            return Err(Error::new(format!("{location} root is {} and not screen", node.name())));
        }
        let extended = apply_screen_extends(factory, &node, location, &mut sources)?;
        // an app home's widgets (saved-find-pins, recent-records) and custom-fields are written as the sections they
        // stand for, so every render mode draws them (home_widgets)
        if super::home_widgets::has_home_widgets(&node) {
            super::home_widgets::expand(&node, location)?;
        }
        for item in extended.forms.iter().chain(extended.sections.iter()) {
            if super::home_widgets::has_home_widgets(item) {
                super::home_widgets::expand(item, location)?;
            }
        }
        // a screen at a preview's proposed text: each expression the render units inline is evaluated from a string as
        // a region of the preview's allow-list host, and a name or size they write into the page as it is holds no
        // markup (SEC-AI-102)
        if super::overlay::active()
            && sources
                .iter()
                .any(|source| super::overlay::text_of(&source.location).is_some())
        {
            guard_proposed_attributes(&node, location)?;
            for item in extended.forms.iter().chain(extended.sections.iter()) {
                guard_proposed_attributes(item, location)?;
            }
        }
        if crate::devtools::is_dev_instance() {
            // F10: each widget element keeps the file that wrote it, merged ones their screen-extend's
            for root in node
                .children()
                .iter()
                .filter(|child| child.has_name("widgets") || child.has_name("fail-widgets"))
            {
                super::stamp::stamp_tree(root);
            }
            // a form merge's own attributes go onto the base form, which keeps its file: only what it adds is stamped
            for item in &extended.forms {
                for child in item.children() {
                    super::stamp::stamp_tree(&child);
                }
            }
            for item in &extended.sections {
                super::stamp::stamp_tree(item);
            }
        }
        Self::build(facade, factory, &node, location, depth, extended, sources)
    }

    fn build(
        facade: &ScreenFacade,
        factory: &ExecutionContextFactory,
        node: &MNode,
        location: &str,
        depth: usize,
        extended: Extended,
        mut sources: Vec<Source>,
    ) -> Result<Self, Error> {
        let file = location.rsplit('/').next().unwrap_or(location);
        let screen_name = file.split('.').next().unwrap_or(file).to_string();
        let int_attr = |name: &str| node.attribute(name).and_then(|text| text.trim().parse::<i64>().ok());
        let list_attr = |name: &str| -> Vec<String> {
            node.attribute(name)
                .map(|text| {
                    text.split(',')
                        .map(|part| part.trim().to_string())
                        .filter(|part| !part.is_empty())
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut render_modes = list_attr("render-modes");
        if render_modes.is_empty() {
            render_modes.push("all".to_string());
        }

        let web = node.first_named("web-settings");
        let web = WebSettings {
            allow_web_request: web
                .as_ref()
                .is_none_or(|web| !web.attribute_is("allow-web-request", "false")),
            require_encryption: web
                .as_ref()
                .is_none_or(|web| !web.attribute_is("require-encryption", "false")),
            mime_type: web
                .as_ref()
                .and_then(|web| web.attribute("mime-type"))
                .filter(|text| !text.is_empty()),
            character_encoding: web
                .as_ref()
                .and_then(|web| web.attribute("character-encoding"))
                .filter(|text| !text.is_empty()),
        };

        let always_element = node.first_named("always-actions");
        let always_actions = match &always_element {
            Some(actions) => Some(Actions::of_screen(actions, &format!("{location} always-actions"))?),
            None => None,
        };
        let pre_element = node.first_named("pre-actions");
        let pre_actions = match &pre_element {
            Some(actions) => Some(Actions::of_screen(actions, &format!("{location} pre-actions"))?),
            None => None,
        };

        // Read before the rows, so a write while they load makes this definition stale.
        let config_generation = screen_config_generation(factory);
        let menu_from = sources.len();
        let (subscreens, rows_read) = load_subscreens(facade, factory, node, location, &mut sources)?;
        // the subscreens' files, read for their menu titles: a proposed one does not make this screen's text proposed
        let menu_sources = menu_from..sources.len();
        // Built without rows that could not be read, the definition is stale at once and is built again next time.
        let config_generation = if rows_read { config_generation } else { STALE_GENERATION };
        let mut macro_templates = BTreeMap::new();
        for template in node.named_iter("macro-template") {
            if let (Some(kind), Some(from)) = (template.attribute("type"), template.attribute("location")) {
                macro_templates.insert(kind, from);
            }
        }

        let label = format!("{location} screen");
        let root = SectionDef::of(node, "", &label)?;
        let mut sections = BTreeMap::new();
        let mut forms: BTreeMap<String, FormDef> = BTreeMap::new();
        let mut trees = BTreeMap::new();
        let mut has_tab_menu = false;
        for widget_root in ["widgets", "fail-widgets"] {
            let Some(widgets) = node.first_named(widget_root) else {
                continue;
            };
            let mut found = Vec::new();
            descendants(&widgets, &mut found);
            for item in found {
                let name = item.attribute("name").unwrap_or_default();
                match &*item.name_rc() {
                    "section" | "section-iterate" => {
                        let label = format!("{location} section {name}");
                        sections.insert(name.clone(), SectionDef::of(&item, &name, &label)?);
                    }
                    "section-include" => {
                        pull_section_include(
                            facade,
                            factory,
                            &item,
                            location,
                            depth,
                            &mut sections,
                            &mut forms,
                            &mut trees,
                            &mut sources,
                        )?;
                    }
                    kind @ ("form-single" | "form-list") => {
                        forms.insert(
                            name.clone(),
                            FormDef {
                                name: name.clone(),
                                list: kind == "form-list",
                                dynamic: item.attribute_is("dynamic", "true"),
                                node: XmlFragment::of(&item),
                                extensions: extended
                                    .forms
                                    .iter()
                                    .filter(|other| other.has_name(kind) && other.attribute_is("name", &name))
                                    .map(XmlFragment::of)
                                    .collect(),
                                extends: item.attribute("extends"),
                                saved_finds: item.attribute_is("saved-finds", "true"),
                                find_key: super::saved_finds::FindKeySource::of(&item),
                            },
                        );
                    }
                    "tree" => {
                        trees.insert(
                            name.clone(),
                            TreeDef {
                                name,
                                node: XmlFragment::of(&item),
                            },
                        );
                    }
                    "subscreens-panel" | "subscreens-menu" => {
                        // a wizard's steps and a stack's breadcrumb are its own menu, as tabs are
                        let kind = item.attribute("type").unwrap_or_default();
                        if kind.is_empty() || kind == "tab" || kind == "wizard" || kind == "stack" {
                            has_tab_menu = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        // A section in a screen-extend file replaces the base section of the same name.
        for item in &extended.sections {
            let name = item.attribute("name").unwrap_or_default();
            let label = format!("{location} extended section {name}");
            sections.insert(name.clone(), SectionDef::of(item, &name, &label)?);
        }

        // The transitions after the forms: a shortcut's multi default depends on the multi forms that post to it, and a
        // multi call there takes row values only for their fields (None when a form's fields are not known here).
        let multi_forms = multi_forms(facade, factory, &forms, depth);
        let mut multi_rows: BTreeMap<String, Option<BTreeSet<String>>> = BTreeMap::new();
        for multi in &multi_forms {
            match multi_rows.get_mut(&multi.transition) {
                Some(Some(fields)) => match &multi.fields {
                    Some(more) => fields.extend(more.iter().cloned()),
                    None => {
                        multi_rows.insert(multi.transition.clone(), None);
                    }
                },
                Some(None) => {}
                None => {
                    multi_rows.insert(multi.transition.clone(), multi.fields.clone());
                }
            }
        }
        let multi_targets: BTreeSet<String> = multi_rows.keys().cloned().collect();
        let mut transitions: Vec<TransitionDef> = Vec::new();
        for transition in node.named_iter("transition") {
            transitions.push(TransitionDef::of(&transition, location, &multi_targets)?);
        }
        for include in node.named_iter("transition-include") {
            let (name, from) = (
                include.attribute("name").unwrap_or_default(),
                include.attribute("location").unwrap_or_default(),
            );
            let other = facade.screen_def_at(factory, &from, depth + 1)?;
            let method = include.attribute("method");
            let Some(found) = other.transition(&name, method.as_deref()) else {
                return Err(Error::new(format!(
                    "{location}: transition-include could not find transition {name} in {from}"
                )));
            };
            let mut included = if multi_targets.contains(&name) {
                found.as_multi_target()?
            } else {
                found.clone()
            };
            included.screen_location = location.to_string();
            transitions.push(included);
            sources.extend(other.sources.iter().cloned());
        }

        for implicit in [
            Implicit::Actions,
            Implicit::FormSelectColumns,
            Implicit::FormSaveFind,
            Implicit::ScreenDoc,
            Implicit::ScanResolve,
        ] {
            let transition = TransitionDef::implicit(location, implicit);
            if !transitions.iter().any(|item| item.name == transition.name) {
                transitions.push(transition);
            }
        }
        // a multi form that posts to a transition of another screen: the rule above does not reach it there
        for multi in &multi_forms {
            if !transitions.iter().any(|item| item.name == multi.transition) {
                tracing::warn!(
                    "{location}: multi form {} posts to {}, which is not a transition of this screen: its service-call \
                     there is a multi call only with multi=\"parameter\" or multi=\"true\" written on it, and takes \
                     every posted row field",
                    multi.form,
                    multi.transition
                );
            }
        }
        let pinned = pinned_names(always_element.as_ref(), &parameters_of(node));

        let agent = super::agent_tools::of(node, location, &mut sources, |from, sources| {
            merged_screen(factory, from, sources)
        });

        let mut server_static = list_attr("server-static");
        let server_static_auto = server_static.is_empty() && is_placeholder(node);
        if server_static_auto {
            server_static.push("all".to_string());
        }

        let update_in_place = !node.attribute_is("update-in-place", "false")
            && !server_static.iter().any(|mode| matches!(mode.as_str(), "all" | "qvt"));

        let default_menu_title = node
            .attribute("default-menu-title")
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| pretty_menu_name(location));
        Ok(Self {
            location: location.to_string(),
            screen_name,
            authentication: Authentication::of(node.attribute("require-authentication")),
            standalone: node.attribute_is("standalone", "true"),
            allow_extra_path: node.attribute_is("allow-extra-path", "true"),
            begin_transaction: node.attribute_is("begin-transaction", "true"),
            transaction_timeout: int_attr("transaction-timeout"),
            include_child_content: node.attribute_is("include-child-content", "true"),
            history: !node.attribute_is("history", "false"),
            track_artifact_hit: !node.attribute_is("track-artifact-hit", "false"),
            login_path: node.attribute("login-path").filter(|text| !text.is_empty()),
            default_menu_title,
            description: node
                .attribute("description")
                .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|text| !text.is_empty()),
            default_menu_index: int_attr("default-menu-index"),
            menu_image: node.attribute("menu-image").filter(|text| !text.is_empty()),
            menu_image_type: node
                .attribute("menu-image-type")
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| "url-screen".to_string()),
            screen_theme_type: node
                .attribute("screen-theme-type-enum-id")
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| "STT_INTERNAL".to_string()),
            density: node
                .attribute("density")
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty()),
            update_in_place,
            ai_opt_out: node.attribute("ai-opt-out").is_some_and(|text| text.trim() == "true"),
            render_modes,
            text_locations: text_locations(node),
            server_static,
            server_static_auto,
            web,
            macro_templates,
            parameters: parameters_of(node),
            always_actions,
            pre_actions,
            always_client_context: client_context_of(always_element.as_ref()),
            pre_client_context: client_context_of(pre_element.as_ref()),
            transitions,
            multi_rows,
            pinned_names: pinned,
            subscreens,
            root,
            sections,
            forms,
            trees,
            has_tab_menu,
            shell_providers: super::shell::ShellProviders::of(node, location),
            ext_items: super::ext::of(node, location),
            agent_skill: agent.skill,
            agent_tools: agent.tools,
            agent_tool_errors: agent.errors,
            client_libraries: client_libraries(node, location)?,
            source: XmlFragment::of(node),
            proposed: proposed_build(location, &sources, menu_sources),
            sources,
            checked_at: std::sync::atomic::AtomicI64::new(super::cache::now_millis()),
            config_generation,
            generated: super::generate::Generated::default(),
        })
    }
}

/// The attributes whose text the render units write into a unit's code as a JavaScript expression of their own (not
/// through `ec.resource.expand`, `expression` or `condition`, nor an engine entry, which run as a region already), or
/// may: a
/// widget's or a field's `condition`, a field's `hide`, a form-single's `map`, a `text-map`, a `currency-unit-field`, a
/// `disable-condition`, a `move-condition`, and a report's `variables`, `dashboard`, `frames`, `frame` and `panel`.
const INLINE_EXPRESSIONS: &[&str] = &[
    "condition",
    "hide",
    "map",
    "text-map",
    "currency-unit-field",
    "disable-condition",
    "move-condition",
    "variables",
    "dashboard",
    "frames",
    "frame",
    "panel",
];

/// The attributes whose text a render unit writes into the page as it is, not encoded, as the XSD gives them a name or
/// a number: a `field-ref`'s or a form's `name` (an error note, a boundary comment), a container's `id` and `type`, a
/// panel's `size`, a box body's `height`, a `width`.
const WRITTEN_AS_IS: &[&str] = &["name", "id", "type", "size", "height", "width"];

/// The menu titles of a proposed definition, which the trusted shell expands (`Header.html.fancy`, the path titles, the
/// menu data): made literal at load, with no markup and no `$`, so nothing of them runs as `${}` (SEC-AI-102).
const MENU_TITLES: &[&str] = &["default-menu-title", "menu-title"];

/// `text` with no character that would end the attribute, the comment or the tag it is written into, nor start one.
fn markup_free(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '<' | '>' | '"' | '\'' | '&' | '`'))
        .collect::<String>()
        .replace("--", "-")
}

/// The elements whose content is actions, compiled and run whole as a region of the preview's allow-list host: their
/// attributes are left as they are.
const ACTION_ELEMENTS: &[&str] = &[
    "actions",
    "always-actions",
    "pre-actions",
    "row-actions",
    "condition",
    "entity-find",
    "entity-find-one",
    "entity-find-count",
];

/// `text` as a JavaScript string literal with every character but a letter, a digit and a space as a `\u` escape, so
/// no quote, backtick, `${`, backslash, line end or `</script` of it is code wherever the literal is written.
fn escaped_literal(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for unit in text.encode_utf16() {
        match char::from_u32(u32::from(unit)) {
            Some(c) if c.is_ascii_alphanumeric() || c == ' ' => out.push(c),
            _ => {
                let _ = write!(out, "\\u{unit:04x}");
            }
        }
    }
    out.push('"');
    out
}

/// For a screen at proposed text, outside its [`ACTION_ELEMENTS`]: replace each [`INLINE_EXPRESSIONS`] attribute of
/// `node` and its descendants with `ec.resource.expression("…", "")`, its text an escaped string literal evaluated as
/// an engine expression entry, a region of the preview's allow-list host whose value comes back as data, so no text of
/// it is spliced into a render unit's code; refuse one that is not a single JavaScript expression alone; and take the
/// markup out of each [`WRITTEN_AS_IS`] attribute (SEC-AI-102).
fn guard_proposed_attributes(node: &MNode, location: &str) -> Result<(), Error> {
    if ACTION_ELEMENTS.contains(&node.name().as_str()) {
        return Ok(());
    }
    for (name, value) in node.attributes() {
        if WRITTEN_AS_IS.contains(&name.as_str()) || MENU_TITLES.contains(&name.as_str()) {
            let mut free = markup_free(&value);
            if MENU_TITLES.contains(&name.as_str()) {
                free = free.replace('$', "");
            }
            if free != value {
                node.set_attribute(name, free);
            }
            continue;
        }
        let text = value.trim();
        if text.is_empty() || !INLINE_EXPRESSIONS.contains(&name.as_str()) {
            continue;
        }
        // the text is not echoed: the message may be shown on the page
        if !crate::script::parse::is_single_expression(text) {
            return Err(Error::new(format!(
                "{location}: the {name} of a {} is not one JavaScript expression",
                node.name()
            )));
        }
        node.set_attribute(name, format!("ec.resource.expression({}, \"\")", escaped_literal(text)));
    }
    for child in node.child_iter() {
        guard_proposed_attributes(&child, location)?;
    }
    Ok(())
}

/// Whether the screen being built stands at a preview's proposed text (its own, a screen-extend's, or that of a screen
/// it includes a form, section or transition from; not a subscreen's whose menu title it reads); marks its location
/// on the overlay when it does, so its frame is known for one ([`super::overlay::is_proposed`], SEC-AI-102).
fn proposed_build(location: &str, sources: &[Source], menu_sources: std::ops::Range<usize>) -> bool {
    let proposed = super::overlay::active()
        && sources
            .iter()
            .enumerate()
            .any(|(at, source)| !menu_sources.contains(&at) && super::overlay::text_of(&source.location).is_some());
    if proposed {
        super::overlay::mark_proposed(location);
    }
    proposed
}

/// Elements of a `screen-extend` file that the base screen load needs after the merge.
#[derive(Default)]
struct Extended {
    sections: Vec<MNode>,
    forms: Vec<MNode>,
}

/// The screen file at `location` with its `screen-extend`s merged, for what another screen takes of it without its
/// definition (an `agent-tool-include`). Its files are added to `sources`, also when it does not read, so that a screen
/// that takes from it is read again once it changes.
pub(super) fn merged_screen(
    factory: &ExecutionContextFactory,
    location: &str,
    sources: &mut Vec<Source>,
) -> Result<MNode, Error> {
    if remote_location(location) {
        return Err(Error::new("a screen is not read from another server"));
    }
    let resource = factory.resource().get(location)?;
    if !resource.exists() {
        // the deepest directory of its path is a source, so the file added there later is seen
        let path = location
            .strip_prefix("component://")
            .and_then(|rest| rest.split_once('/'))
            .and_then(|(name, rest)| {
                let components = factory.components();
                let component = components.iter().find(|component| component.name == name)?;
                Some(component.location.join(rest))
            });
        if let Some(dir) = path
            .as_deref()
            .and_then(|path| path.ancestors().skip(1).find(|dir| dir.is_dir()))
        {
            sources.push(Source::of(factory, &dir.to_string_lossy()));
        }
        return Err(Error::new("no such screen"));
    }
    sources.push(Source::of(factory, location));
    let node = MNode::parse_text(location, &resource.read_text()?).map_err(Error::from)?;
    if !node.has_name("screen") {
        return Err(Error::new(format!("its root is {} and not screen", node.name())));
    }
    apply_screen_extends(factory, &node, location, sources)?;
    Ok(node)
}

/// The path, in the component at the directory `component`, of its `screen-extend` of the screen at `location`: the full
/// one (`screen-extend/example/screen/Gallery/ExampleDetail.xml`), or the short one, the path under the screen's own
/// `screen` directory (`screen-extend/Gallery/ExampleDetail.xml`), where only that is there. The render reads this
/// file, so whatever writes an extension writes this one: a full one made beside a short one hides it. A file an overlay
/// ([`super::overlay`]) stands at is there.
#[must_use]
pub fn screen_extend_path(component: &Path, location: &str) -> String {
    let after_scheme = location.split_once("://").map_or(location, |(_, rest)| rest);
    let full = format!("screen-extend/{}", after_scheme.trim_start_matches('/'));
    let is_there = |path: &str| {
        let file = component.join(path);
        file.is_file() || super::overlay::text_of(&file.to_string_lossy()).is_some()
    };
    after_scheme
        .split_once("/screen/")
        .map(|(_, after)| format!("screen-extend/{after}"))
        .filter(|short| !is_there(&full) && is_there(short))
        .unwrap_or(full)
}

/// The locations of the screens that the `screen-extend` file at `location` extends, [`screen_extend_path`] the other way
/// round: the one its full path names, else, at a short path, the screen at that path under `screen` in each of
/// `components`. One that the file's component extends at the full path is left out, since that file is read in its place.
#[must_use]
pub fn extended_screens(components: &[ComponentInfo], location: &str) -> Vec<String> {
    let Some((own, rest)) = location.split_once("/screen-extend/") else {
        return Vec::new();
    };
    let own = own.strip_prefix("component://").unwrap_or(own);
    let named = |name: &str| components.iter().find(|component| component.name == name);
    if let Some((name, path)) = rest.split_once('/') {
        if named(name).is_some_and(|component| component.location.join(path).is_file()) {
            return vec![format!("component://{rest}")];
        }
    }
    let read_in_its_place = |extended: &ComponentInfo| {
        let full = format!("screen-extend/{}/screen/{rest}", extended.name);
        named(own).is_some_and(|component| component.location.join(full).is_file())
    };
    components
        .iter()
        .filter(|component| component.location.join("screen").join(rest).is_file() && !read_in_its_place(component))
        .map(|component| format!("component://{}/screen/{rest}", component.name))
        .collect()
}

fn apply_screen_extends(
    factory: &ExecutionContextFactory,
    screen: &MNode,
    location: &str,
    sources: &mut Vec<Source>,
) -> Result<Extended, Error> {
    let after_scheme = location.split_once("://").map_or(location, |(_, rest)| rest);
    let after_screen = after_scheme.split_once("/screen/").map(|(_, rest)| rest);
    let mut extended = Extended::default();
    for component in factory.components().iter() {
        let directory = component.location.join("screen-extend");
        let full = directory.join(after_scheme.trim_start_matches('/'));
        // an overlaid screen-extend file (a proposal's or a draft's) stands at its path whether one is there or not,
        // its directory too
        let overlaid = |path: &Path| super::overlay::text_of(&path.to_string_lossy());
        let overlaid_here = super::overlay::active()
            && (overlaid(&full).is_some()
                || after_screen.is_some_and(|after| overlaid(&directory.join(after)).is_some()));
        if !directory.is_dir() && !overlaid_here {
            continue;
        }
        let found = component
            .location
            .join(screen_extend_path(&component.location, location));
        if let Some(text) = overlaid(&found) {
            // a source, as a file is: what stands at an overlay's text is known by it (sri::active_overlaid)
            sources.push(Source {
                location: found.to_string_lossy().into_owned(),
                modified: None,
            });
            match MNode::parse_text(&found.to_string_lossy(), &text) {
                Ok(extend) => merge_extend(screen, &extend, location, &mut extended),
                Err(err) => tracing::error!("screen-extend {} of {location} left out: {err}", found.display()),
            }
            continue;
        }
        if !found.is_file() {
            // Not there: the deepest directory of each place it could go is a source, so a file added there later
            // makes this definition stale.
            for place in std::iter::once(full).chain(after_screen.map(|after| directory.join(after))) {
                if let Some(existing) = place.ancestors().skip(1).find(|dir| dir.is_dir()) {
                    let existing = existing.to_string_lossy().into_owned();
                    if !sources.iter().any(|source| source.location == existing) {
                        sources.push(Source::of(factory, &existing));
                    }
                }
            }
            continue;
        }
        let path = found.to_string_lossy().into_owned();
        let modified = std::fs::metadata(&found)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok());
        sources.push(Source {
            location: path.clone(),
            modified,
        });
        // one extension that does not parse is left out, not the screen: it stays a source, so its fix reloads it
        match MNode::parse_file(Path::new(&path)) {
            Ok(extend) => merge_extend(screen, &extend, location, &mut extended),
            Err(err) => tracing::error!("screen-extend {path} of {location} left out: {err}"),
        }
    }
    Ok(extended)
}

fn merge_extend(screen: &MNode, extend: &MNode, location: &str, extended: &mut Extended) {
    // The sections and forms that extend the screen's own by name: those outside a widgets-extend, whose widgets are new
    // ones inserted into the screen (a form there is a form of its own, read with the merged screen).
    let mut found = Vec::new();
    for child in extend.children() {
        if child.name() == "widgets-extend" {
            continue;
        }
        let wanted = matches!(
            child.name().as_str(),
            "section" | "section-iterate" | "form-single" | "form-list"
        );
        if wanted {
            found.push(child.clone());
        }
        descendants(&child, &mut found);
    }
    for item in found {
        match &*item.name_rc() {
            "section" | "section-iterate" => extended.sections.push(item),
            "form-single" | "form-list" => extended.forms.push(item),
            _ => {}
        }
    }
    screen.copy_attributes_from(extend);
    for child in ["parameter", "transition", "transition-include"] {
        let keys: &[&str] = &["name"];
        screen.merge_children_by_keys(extend, child, keys, None);
    }
    super::agent_tools::merge_extend(screen, extend);
    if let Some(over) = extend.first_named("subscreens") {
        match screen.first_named("subscreens") {
            Some(base) => base.merge_node_with_child_key(&over, "subscreens-item", &["name"], None),
            None => screen.append_node(over.deep_copy()),
        }
    }
    if let Some(over) = extend.first_named("shell-providers") {
        match screen.first_named("shell-providers") {
            Some(base) => super::shell::merge_extend(&base, &over),
            None => screen.append_node(over.deep_copy()),
        }
    }
    screen.merge_children_by_keys(extend, "client-library", &["library", "render-mode"], None);
    for kind in ["ext-action", "ext-panel"] {
        super::ext::merge_extend(screen, extend, kind);
    }
    for actions_extend in extend.children_named("actions-extend") {
        let kind = actions_extend
            .attribute("type")
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "actions".to_string());
        let current = screen.first_named(&kind).unwrap_or_else(|| screen.append(kind.clone()));
        // the names the extension's actions need sent to the client are added to the screen's (SEC-RTE-02)
        if let Some(added) = actions_extend
            .attribute("client-context")
            .filter(|text| !text.trim().is_empty())
        {
            let mut names = client_context_of(Some(&current));
            for name in client_context_names(&added) {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            current.set_attribute("client-context", names.join(","));
        }
        let copies: Vec<MNode> = actions_extend.children().iter().map(MNode::deep_copy).collect();
        actions_extend.with_attribute("when", |value| match value {
            Some("replace") => {
                current.clear_children();
                for copy in copies {
                    current.append_node(copy);
                }
            }
            Some("before") => {
                for (offset, copy) in copies.into_iter().enumerate() {
                    current.insert_node(offset, copy);
                }
            }
            _ => {
                for copy in copies {
                    current.append_node(copy);
                }
            }
        })
    }
    for widgets_extend in extend.children_named("widgets-extend") {
        let Some(target) = widgets_extend.attribute("name").filter(|text| !text.is_empty()) else {
            continue;
        };
        let mut matches = Vec::new();
        breadth_first(screen, &mut |candidate| {
            if candidate.attribute_is("name", &target) || candidate.attribute_is("id", &target) {
                matches.push(candidate.clone());
            }
        });
        for matched in matches {
            let Some(parent) = matched.parent() else {
                tracing::warn!("screen-extend element {target} has no parent in {location}");
                continue;
            };
            let Some(mut index) = parent.index_of(&matched) else {
                continue;
            };
            let place = widgets_extend.attribute("where").unwrap_or_default();
            if place == "prepend" || place == "append" {
                // Inside the named element, first or last (plans/archive/design-dev-aide.md F16): a section's widgets, a box's
                // body, or the element itself.
                let inner = widget_body(&matched);
                let start = if place == "prepend" { 0 } else { inner.child_count() };
                for (offset, child) in widgets_extend.children().iter().enumerate() {
                    inner.insert_node(start + offset, child.deep_copy());
                }
                continue;
            }
            if place == "after" {
                index += 1;
            }
            for (offset, child) in widgets_extend.children().iter().enumerate() {
                parent.insert_node(index + offset, child.deep_copy());
            }
        }
    }
}

/// Where widgets go inside a named element: a `section`'s or `section-iterate`'s `widgets`, a `container-box`'s
/// `box-body` (or `box-body-nopad`), else the element itself (a `container`, a `container-row`'s `row-col`).
fn widget_body(element: &MNode) -> MNode {
    let inner = match element.name().as_str() {
        "section" | "section-iterate" => element.first_named("widgets"),
        "container-box" => element
            .first_named("box-body")
            .or_else(|| element.first_named("box-body-nopad")),
        _ => None,
    };
    inner.unwrap_or_else(|| element.clone())
}

fn breadth_first(root: &MNode, visit: &mut dyn FnMut(&MNode)) {
    let mut queue = std::collections::VecDeque::from(root.children());
    while let Some(node) = queue.pop_front() {
        visit(&node);
        queue.extend(node.children());
    }
}

/// Every element below `root` that is a section, form, tree, section-include, or subscreens
/// panel or menu, in document order. Nested ones are included.
/// The literal `location`s of the `render-mode` `text` elements under the screen's widgets, at any depth.
fn text_locations(node: &MNode) -> Vec<String> {
    fn walk(node: &MNode, in_render_mode: bool, out: &mut Vec<String>) {
        node.for_each_child(|child| {
            if in_render_mode && child.has_name("text") {
                if let Some(location) = child
                    .attribute("location")
                    .filter(|text| !text.is_empty() && !text.contains("${"))
                {
                    out.push(location);
                }
            }
            walk(child, child.has_name("render-mode"), out);
        });
    }
    let mut out = Vec::new();
    for root in ["widgets", "fail-widgets"] {
        if let Some(widgets) = node.first_named(root) {
            walk(&widgets, false, &mut out);
        }
    }
    out
}

fn descendants(root: &MNode, out: &mut Vec<MNode>) {
    root.for_each_child(|child| {
        let wanted = child.with_name(|name| {
            matches!(
                name,
                "section"
                    | "section-iterate"
                    | "section-include"
                    | "form-single"
                    | "form-list"
                    | "tree"
                    | "subscreens-panel"
                    | "subscreens-menu"
            )
        });
        if wanted {
            out.push(child.clone());
        }
        descendants(child, out);
    });
}

/// A screen whose widgets are only the subscreens placeholders renders the same every time. An empty widgets
/// element is not one: such a screen holds transitions or redirects from its actions, which must run (MKT-UI-004).
fn is_placeholder(node: &MNode) -> bool {
    let Some(widgets) = node.first_named("widgets") else {
        return false;
    };
    let children = widgets.children();
    !children.is_empty()
        && children.iter().all(|child| {
            matches!(
                child.name().as_str(),
                "subscreens-panel" | "subscreens-active" | "subscreens-menu"
            )
        })
}

#[expect(clippy::too_many_arguments)]
fn pull_section_include(
    facade: &ScreenFacade,
    factory: &ExecutionContextFactory,
    include: &MNode,
    location: &str,
    depth: usize,
    sections: &mut BTreeMap<String, SectionDef>,
    forms: &mut BTreeMap<String, FormDef>,
    trees: &mut BTreeMap<String, TreeDef>,
    sources: &mut Vec<Source>,
) -> Result<(), Error> {
    let mut from = include.attribute("location").unwrap_or_default();
    let mut name = include.attribute("name").unwrap_or_default();
    if from.contains("${") || name.contains("${") {
        sections.insert(
            name.clone(),
            SectionDef {
                name: name.clone(),
                kind: SectionKind::Include { location: from, name },
                condition: None,
                actions: None,
                client_context: Vec::new(),
                widgets: None,
                fail_widgets: None,
            },
        );
        return Ok(());
    }
    if let Some((path, section)) = from.split_once('#') {
        name = section.to_string();
        from = path.to_string();
    }
    let other = facade.screen_def_at(factory, &from, depth + 1)?;
    let Some(section) = other.sections.get(&name) else {
        return Err(Error::new(format!(
            "{location}: could not find section {name} to include at {from}"
        )));
    };
    sections.insert(name.clone(), section.clone());
    // As Java's pullSectionInclude: only the sections, forms and trees inside the included section come along, and a
    // section-include inside it is pulled the same way, from its own location: the sections, forms and trees nested in
    // the section it includes are then found from this screen too.
    let mut names: Vec<(String, String, MNode)> = Vec::new();
    for fragment in [&section.widgets, &section.fail_widgets].into_iter().flatten() {
        collect_named(&fragment.node()?, &mut names);
    }
    for (element, key, node) in names {
        match element.as_str() {
            "section-include" => {
                if depth >= MAX_INCLUDE_DEPTH {
                    return Err(Error::new(format!(
                        "{location}: section includes are nested too deeply at {from}"
                    )));
                }
                pull_section_include(
                    facade,
                    factory,
                    &node,
                    &from,
                    depth + 1,
                    sections,
                    forms,
                    trees,
                    sources,
                )?;
            }
            "section" | "section-iterate" => {
                if let Some(value) = other.sections.get(&key) {
                    sections.entry(key).or_insert_with(|| value.clone());
                }
            }
            "form-single" | "form-list" => {
                if let Some(value) = other.forms.get(&key) {
                    forms.entry(key).or_insert_with(|| value.clone());
                }
            }
            _ => {
                if let Some(value) = other.trees.get(&key) {
                    trees.entry(key).or_insert_with(|| value.clone());
                }
            }
        }
    }
    sources.extend(other.sources.iter().cloned());
    Ok(())
}

/// The sections, section includes, forms and trees below `node`: element, name and node. A section-include is there
/// without a name too, as its location may name the section after `#`.
fn collect_named(node: &MNode, out: &mut Vec<(String, String, MNode)>) {
    for child in node.child_iter() {
        let element = child.name();
        if element == "section-include" {
            out.push((
                element.clone(),
                child.attribute("name").unwrap_or_default(),
                child.clone(),
            ));
        } else if matches!(
            element.as_str(),
            "section" | "section-iterate" | "form-single" | "form-list" | "tree"
        ) {
            if let Some(name) = child.attribute("name").filter(|name| !name.is_empty()) {
                out.push((element.clone(), name, child.clone()));
            }
        }
        collect_named(&child, out);
    }
}

fn load_subscreens(
    facade: &ScreenFacade,
    factory: &ExecutionContextFactory,
    node: &MNode,
    location: &str,
    sources: &mut Vec<Source>,
) -> Result<(Subscreens, bool), Error> {
    let mut subscreens = Subscreens::default();
    let mut rows_read = true;
    let element = node.first_named("subscreens");
    // The directory named like the screen file, minus .xml, holds subscreens by convention.
    let base = location.strip_suffix(".xml").unwrap_or(location);
    let directory = factory.resource().get(base)?;
    if directory.is_directory() {
        // The directory's own time changes when a file is added or removed; each file's when its menu title does.
        sources.push(Source::of(factory, base));
        let mut entries = directory.children()?;
        entries.sort_by(|left, right| left.location().cmp(right.location()));
        for entry in entries {
            let file = entry
                .location()
                .rsplit(moqui_lib::resource::PATH_SEPARATORS)
                .next()
                .unwrap_or("")
                .to_string();
            let Some(name) = file.strip_suffix(".xml") else {
                continue;
            };
            if !entry.is_file() {
                continue;
            }
            let Ok(root) = MNode::parse_root_only(entry.location(), &entry.read_text()?) else {
                continue;
            };
            if !root.has_name("screen") {
                continue;
            }
            let item_location = format!("{base}/{file}");
            sources.push(Source::of(factory, entry.location()));
            let (menu_include, menu_include_when) =
                menu_include_of(root.attribute("default-menu-include").as_deref(), entry.location());
            subscreens.put(SubscreensItem {
                name: name.to_string(),
                menu_title: root
                    .attribute("default-menu-title")
                    .filter(|text| !text.is_empty())
                    .unwrap_or_else(|| pretty_menu_name(&item_location)),
                menu_index: root
                    .attribute("default-menu-index")
                    .and_then(|text| text.trim().parse().ok()),
                menu_group: root.attribute("default-menu-group").unwrap_or_default(),
                menu_include,
                menu_include_when,
                location: item_location,
                no_sub_path: false,
                disable_when: None,
                user_group_id: None,
                mounted_by: "directory".to_string(),
            });
        }
    }
    if let Some(element) = &element {
        subscreens.default_item = element.attribute("default-item").filter(|text| !text.is_empty());
        subscreens.always_use_full_path = element.attribute_is("always-use-full-path", "true");
        for item in element.named_iter("conditional-default") {
            let (condition, name) = (
                item.attribute("condition").unwrap_or_default(),
                item.attribute("item").unwrap_or_default(),
            );
            if condition.is_empty() || name.is_empty() {
                continue;
            }
            crate::script::parse_js(&condition).map_err(|err| {
                Error::new(format!(
                    "{location}: conditional-default `{condition}`: {}",
                    err.message()
                ))
            })?;
            subscreens.conditional_defaults.push((condition, name));
        }
        for item in element.named_iter("subscreens-item") {
            if let Some(item) = subscreens_item_of(factory, base, &item, sources, "item") {
                subscreens.put(item);
            }
        }
    }
    // Conf `screen-facade/screen` adds and overrides items for a screen by location.
    if let Some(conf) = facade.conf().screens.get(location) {
        for item in &conf.items {
            if let Some(item) = subscreens_item_of(factory, base, &item.node(), sources, "conf") {
                subscreens.put(item);
            }
        }
        if let Some(default) = &conf.default_subscreen {
            subscreens.default_item = Some(default.clone());
        }
    }
    // `moqui.screen.SubscreensItem` rows add and replace items last, as Java: this is how a component mounts its app
    // under `apps` from its data. The user group is checked when the item is used, not here, since the definition is
    // shared by every user.
    if let Some(entity) = factory.entity() {
        let _authz = crate::context::ExecutionContext::with_current(crate::context::ExecutionContext::disable_authz);
        let rows = entity.find("moqui.screen.SubscreensItem").and_then(|find| {
            find.eq("screenLocation", moqui_lib::object::Value::string(location))
                .use_cache(true)
                .list()
        });
        match rows {
            Ok(rows) => {
                for row in rows.values() {
                    let text = |name: &str| {
                        row.get(name)
                            .map(moqui_lib::object::to_plain_string)
                            .filter(|text| !text.is_empty())
                    };
                    let Some(name) = text("subscreenName") else {
                        continue;
                    };
                    let item_location = text("subscreenLocation").unwrap_or_else(|| format!("{base}/{name}.xml"));
                    let target = target_menu(factory, &item_location);
                    sources.push(Source::of(factory, &item_location));
                    let menu_title = text("menuTitle").unwrap_or(target.title);
                    if text("makeDefault").as_deref() == Some("Y") {
                        subscreens.default_item = Some(name.clone());
                    }
                    subscreens.put(SubscreensItem {
                        menu_index: text("menuIndex").and_then(|index| index.trim().parse().ok()),
                        menu_include: text("menuInclude").as_deref() == Some("Y"),
                        menu_include_when: None,
                        no_sub_path: text("noSubPath").as_deref() == Some("Y"),
                        disable_when: None,
                        user_group_id: text("userGroupId"),
                        mounted_by: "row".to_string(),
                        name,
                        location: item_location,
                        menu_title,
                        menu_group: target.group,
                    });
                }
            }
            // A database without the screen tables (a bare test factory) has no rows to add.
            Err(err) if screen_entity_absent(&entity, "moqui.screen.SubscreensItem") => {
                tracing::debug!("no SubscreensItem rows for {location}: {err}");
            }
            Err(err) => {
                tracing::warn!(
                    "could not read SubscreensItem rows for {location}; reading them again next time: {err}"
                );
                rows_read = false;
            }
        }
    }
    Ok((subscreens, rows_read))
}

/// What the screen at a location says of its own place in a menu.
struct TargetMenu {
    /// Its `default-menu-title`, else its pretty file name.
    title: String,
    /// Its `default-menu-group`, empty for none.
    group: String,
}

fn target_menu(factory: &ExecutionContextFactory, location: &str) -> TargetMenu {
    let root = factory
        .resource()
        .get(location)
        .ok()
        .filter(|resource| resource.exists() && resource.is_file())
        .and_then(|resource| resource.read_text().ok())
        .and_then(|text| MNode::parse_root_only(location, &text).ok());
    let attribute = |name: &str| {
        root.as_ref()
            .and_then(|root| root.attribute(name))
            .filter(|text| !text.is_empty())
    };
    TargetMenu {
        title: attribute("default-menu-title").unwrap_or_else(|| pretty_menu_name(location)),
        group: attribute("default-menu-group").unwrap_or_default(),
    }
}

fn subscreens_item_of(
    factory: &ExecutionContextFactory,
    base: &str,
    item: &MNode,
    sources: &mut Vec<Source>,
    how: &str,
) -> Option<SubscreensItem> {
    let name = item.attribute("name").filter(|text| !text.is_empty())?;
    // An empty location means the file named like the item under the screen's directory.
    let location = item
        .attribute("location")
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| format!("{base}/{name}.xml"));
    let own_title = item.attribute("menu-title").filter(|text| !text.is_empty());
    let own_group = item.attribute("menu-group").filter(|text| !text.is_empty());
    // The target's own default-menu-title (else the pretty file name) and default-menu-group, for what the item does
    // not say. They are read again when the target changes.
    let target = (own_title.is_none() || own_group.is_none()).then(|| {
        sources.push(Source::of(factory, &location));
        target_menu(factory, &location)
    });
    let (target_title, target_group) = target.map_or((None, None), |target| (Some(target.title), Some(target.group)));
    let menu_title = own_title.or(target_title).unwrap_or_default();
    let menu_group = own_group.or(target_group).unwrap_or_default();
    let at = match item.file_location() {
        Some(file) => format!("{file}:{}", item.line()),
        None => format!("subscreens-item {name}"),
    };
    let (menu_include, menu_include_when) = menu_include_of(
        item.attribute("menu-include")
            .or_else(|| item.attribute("include-in-menu"))
            .as_deref(),
        &at,
    );
    Some(SubscreensItem {
        name,
        menu_title,
        menu_group,
        menu_index: item.attribute("menu-index").and_then(|text| text.trim().parse().ok()),
        menu_include,
        menu_include_when,
        no_sub_path: item.attribute_is("no-sub-path", "true"),
        disable_when: item.attribute("disable-when").filter(|text| !text.is_empty()),
        user_group_id: None,
        mounted_by: match item.file_location() {
            Some(file) => format!("{how} {file}:{}", item.line()),
            None => how.to_string(),
        },
        location,
    })
}

/// `FindCustomer.xml` is `Find Customer`.
pub(crate) fn pretty_menu_name(location: &str) -> String {
    let file = location.rsplit('/').next().unwrap_or(location);
    let stem = file.split('.').next().unwrap_or(file);
    let mut out = String::new();
    for (index, ch) in stem.chars().enumerate() {
        if ch.is_uppercase() && index > 0 {
            out.push(' ');
        }
        if index == 0 {
            out.extend(ch.to_uppercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn flag(value: Option<String>) -> Option<bool> {
    match value.as_deref() {
        Some("false") => Some(false),
        Some("true") => Some(true),
        _ => None,
    }
}

#[cfg(test)]
#[path = "definition_tests.rs"]
mod tests;
