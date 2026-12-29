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

//! Service definition load. One bad service stays out of the registry.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use moqui_lib::node::MNode;
use moqui_lib::sync::{lock, read, write};

use crate::context::{Error, ExecutionContext, ExecutionContextFactory};
use crate::transaction::TransactionAttribute;

const SEMAPHORE_ENTITY: &str = crate::cluster::lock::ENTITY;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceKind {
    Inline,
    EntityAuto,
    Script,
    Interface,
    RemoteRest,
    /// A service whose body is a function in the Rust service registry. `location` is that function's path.
    Rust,
    Native,
    /// A script service whose language this port does not run, such as Groovy.
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authenticate {
    Required,
    Off,
    AnonymousAll,
    AnonymousView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SemaphoreMode {
    None,
    Fail,
    Wait,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Required {
    True,
    False,
    Disabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Include {
    Pk,
    NonPk,
    All,
}

/// `allow-html`. The default, `none`, rejects text with a `<`. `safe` cleans the markup, as Jsoup
/// does in Java, and `any` leaves it alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AllowHtml {
    #[default]
    None,
    Safe,
    /// The safe set with only this server's images: app text read by signed-in users (SEC-CLI-82).
    App,
    Any,
}

fn allow_html_of(node: &MNode) -> AllowHtml {
    node.with_attribute("allow-html", |value| match value {
        Some("any") => AllowHtml::Any,
        Some("safe") => AllowHtml::Safe,
        Some("app") => AllowHtml::App,
        _ => AllowHtml::None,
    })
}

#[derive(Clone, Debug)]
pub struct AutoParams {
    pub allow_html: AllowHtml,
    pub entity_name: Option<String>,
    pub include: Include,
    pub exclude: Vec<String>,
    pub required: Required,
}

#[derive(Clone, Debug)]
pub enum Check {
    Matches {
        regexp: String,
        message: String,
    },
    NumberRange {
        min: Option<String>,
        min_eq: bool,
        max: Option<String>,
        max_eq: bool,
        message: Option<String>,
    },
    NumberInteger,
    NumberDecimal,
    TextLength {
        min: Option<usize>,
        max: Option<usize>,
    },
    TextEmail,
    TextUrl,
    TextLetters,
    TextDigits,
    TimeRange {
        after: Option<String>,
        before: Option<String>,
        /// A Java date pattern (`MM/yyyy`) the value is read by, as the `format` attribute says.
        format: Option<String>,
    },
    CreditCard {
        types: Option<String>,
    },
    And(Vec<Check>),
    Or(Vec<Check>),
    Not(Vec<Check>),
}

impl Check {
    /// The check's element name (`matches`, `number-range`, `val-or`): the rule of a `moqui.form.validation` event.
    #[must_use]
    pub fn rule(&self) -> &'static str {
        match self {
            Self::Matches { .. } => "matches",
            Self::NumberRange { .. } => "number-range",
            Self::NumberInteger => "number-integer",
            Self::NumberDecimal => "number-decimal",
            Self::TextLength { .. } => "text-length",
            Self::TextEmail => "text-email",
            Self::TextUrl => "text-url",
            Self::TextLetters => "text-letters",
            Self::TextDigits => "text-digits",
            Self::TimeRange { .. } => "time-range",
            Self::CreditCard { .. } => "credit-card",
            Self::And(_) => "val-and",
            Self::Or(_) => "val-or",
            Self::Not(_) => "val-not",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ParamDef {
    pub name: String,
    pub java_type: String,
    pub required: Required,
    /// `default-value`: text with `${}` expanded against the other parameters, then converted.
    pub default_value: Option<String>,
    /// `default`: a JavaScript expression over the other parameters.
    pub default_expr: Option<String>,
    pub allow_html: AllowHtml,
    pub checks: Vec<Check>,
    pub auto: Option<AutoParams>,
    /// `entity-name` and `field-name`: the entity field a form builds this parameter's widget from.
    pub entity_name: Option<String>,
    pub field_name: Option<String>,
    /// `format`, for the date and number widgets of a form.
    pub format: Option<String>,
    /// The `<description>` text, trimmed; none when absent or empty. The service OpenAPI documents it.
    pub description: Option<String>,
    /// Nested `<parameter>` and `<auto-parameters>` elements: the entries of a `Map` parameter, cleaned and checked the
    /// same way; an `auto-parameters` is an unnamed entry with [`ParamDef::auto`], expanded as the service's own are.
    pub children: Vec<ParamDef>,
    /// The attributes the element sets, of [`MERGED_ATTRIBUTES`]: what a parameter of the same name takes from it in
    /// [`merge_param`], as Java's `mergeParameter` copies the element's attributes.
    pub given: BTreeSet<&'static str>,
}

/// The parameter attributes [`merge_param`] copies onto a parameter of the same name.
const MERGED_ATTRIBUTES: [&str; 8] = [
    "type",
    "required",
    "default-value",
    "default",
    "allow-html",
    "entity-name",
    "field-name",
    "format",
];

/// Java's `mergeParameter`: a parameter already in `params` with the same name takes the attributes `param` sets, its
/// checks and its nested parameters, and keeps its place, so one that sets only `required` keeps the earlier `type`;
/// any other is added at the end. `auto-parameters` are added as they are, to be expanded and merged at the call. As
/// Java replaces the `<description>` child, one that `param` has replaces the earlier one, and one it lacks keeps it.
pub fn merge_param(params: &mut Vec<ParamDef>, param: ParamDef) {
    let found = (!param.name.is_empty())
        .then(|| params.iter_mut().find(|have| have.name == param.name))
        .flatten();
    let Some(base) = found else {
        params.push(param);
        return;
    };
    for attribute in &param.given {
        match *attribute {
            "type" => base.java_type.clone_from(&param.java_type),
            "required" => base.required = param.required,
            "default-value" => base.default_value.clone_from(&param.default_value),
            "default" => base.default_expr.clone_from(&param.default_expr),
            "allow-html" => base.allow_html = param.allow_html,
            "entity-name" => base.entity_name.clone_from(&param.entity_name),
            "field-name" => base.field_name.clone_from(&param.field_name),
            "format" => base.format.clone_from(&param.format),
            _ => {}
        }
    }
    if param.description.is_some() {
        base.description = param.description;
    }
    base.given.extend(param.given.iter().copied());
    base.checks.extend(param.checks);
    for child in param.children {
        merge_param(&mut base.children, child);
    }
}

#[derive(Clone, Debug)]
pub struct ImplementRef {
    pub service: String,
    pub required: Option<bool>,
}

/// Trusted identity of a local action. A job cannot change the handler of an admitted version.
#[derive(Clone, Debug)]
pub struct LocalWorkflow {
    pub job: String,
    pub version: String,
}

#[derive(Clone, Debug)]
pub struct ServiceDef {
    pub workflow: Option<LocalWorkflow>,
    pub name: String,
    pub verb: String,
    pub noun: String,
    pub kind: ServiceKind,
    /// The `type` attribute, the sub-type of the service's artifact hits.
    pub service_type: String,
    /// `no-remember-parameters`: the hit does not keep the parameters. An implemented service passes it on.
    pub no_remember_parameters: bool,
    /// `internal`: only the body of another service calls it, which has checked what this one does not.
    pub internal: bool,
    pub location: String,
    /// The registered function when `kind` is [`ServiceKind::Rust`].
    pub rust_fn: Option<super::rust_services::RustServiceFn>,
    pub native_fn: Option<crate::native::NativeServiceFn>,
    pub method: String,
    /// `<actions>` XML, or empty when the service has none.
    pub actions: String,
    pub action_source: Option<moqui_lib::error::SourceLocation>,
    /// `actions` prepared at its first run (plans/archive/Profiling3.md W1). It belongs to `actions` as it was made.
    pub actions_prepared: crate::script::PreparedActions,
    pub authenticate: Authenticate,
    pub authz_action: Option<String>,
    pub validate_input: bool,
    pub transaction: TransactionAttribute,
    /// Whether the definition has a `transaction` attribute: one with none begins its transaction with the cache when
    /// `service-facade@tx-cache` is on (plans/archive/Profiling3.md S1, D3).
    pub transaction_declared: bool,
    /// `no-tx-cache`: flush and stop the transaction cache in place before the service runs.
    pub no_tx_cache: bool,
    /// `read-only`: the service only reads (and may set the user's context), so a server-static screen's always-actions
    /// may call it. MR Moqui only.
    pub read_only: bool,
    /// `outside-effect`: what the service does outside the database, which the read fence and a sim refuse before it runs
    /// ([`crate::entity::fence`]). MR Moqui only.
    pub outside_effect: Option<crate::entity::fence::Effect>,
    pub timeout: Option<Duration>,
    pub semaphore: SemaphoreMode,
    pub semaphore_name: Option<String>,
    pub semaphore_timeout: Duration,
    pub semaphore_sleep: Duration,
    pub semaphore_ignore: Duration,
    pub semaphore_parameter: Option<String>,
    /// `operation`: the stable name of the business operation a call that owns its transaction is
    /// (plans/archive/Monitoring.md, Later: Business operations). MR Moqui only.
    pub operation: Option<String>,
    /// `operation-ref`: the in-parameter whose value is the operation's correlation reference. MR Moqui only.
    pub operation_ref: Option<String>,
    pub in_params: Vec<ParamDef>,
    pub out_params: Vec<ParamDef>,
    pub implements: Vec<ImplementRef>,
    /// The in-parameters with `auto-parameters` expanded, made at the first call (see `validate::declared_in`).
    pub expanded_in: super::validate::ExpandedParams,
    /// The out-parameters expanded, as `expanded_in` (plans/archive/Profiling3.md W4).
    pub expanded_out: super::validate::ExpandedParams,
}

impl ServiceDef {
    pub(crate) fn implicit(name: &str, verb: &str, noun: &str) -> Self {
        Self {
            name: name.to_string(),
            verb: verb.to_string(),
            noun: noun.to_string(),
            kind: ServiceKind::EntityAuto,
            service_type: "entity-implicit".to_string(),
            no_remember_parameters: false,
            internal: false,
            location: String::new(),
            rust_fn: None,
            native_fn: None,
            method: String::new(),
            actions: String::new(),
            action_source: None,
            actions_prepared: crate::script::PreparedActions::default(),
            // As Java's `runImplicitEntityAuto`: no login is needed and the service itself is not authorized; each
            // entity operation it makes is.
            authenticate: Authenticate::Off,
            authz_action: None,
            // As Java's `runImplicitEntityAuto`, the parameters go to the entity-auto runner as they came: it reads the
            // entity's fields and the records nested under a relationship it may write, and nothing else.
            validate_input: false,
            transaction: TransactionAttribute::UseOrBegin,
            transaction_declared: false,
            workflow: None,
            no_tx_cache: false,
            read_only: false,
            outside_effect: None,
            timeout: None,
            semaphore: SemaphoreMode::None,
            semaphore_name: None,
            semaphore_timeout: Duration::from_secs(120),
            semaphore_sleep: Duration::from_secs(5),
            semaphore_ignore: Duration::from_secs(3600),
            semaphore_parameter: None,
            operation: None,
            operation_ref: None,
            in_params: Vec::new(),
            out_params: Vec::new(),
            implements: Vec::new(),
            expanded_in: super::validate::ExpandedParams::default(),
            expanded_out: super::validate::ExpandedParams::default(),
        }
    }

    pub(crate) fn semaphore_entity() -> &'static str {
        SEMAPHORE_ENTITY
    }
}

#[derive(Clone, Default)]
struct Registry {
    services: BTreeMap<String, Arc<ServiceDef>>,
    failures: Vec<String>,
    /// What the files read so far define, so a file found by service name is read alone and merged in
    /// (`implements` and `include` resolve across files).
    loaded: Loaded,
    /// Files looked for by service name, found or not, so a miss is not searched again.
    searched: BTreeSet<PathBuf>,
}

/// The service files read, with their services as defined, before includes and implements resolve.
#[derive(Clone, Default)]
struct Loaded {
    defined: BTreeMap<String, Arc<ServiceDef>>,
    /// The failures found reading the files, with the file of each.
    failures: Vec<(PathBuf, String)>,
    /// Each `service-include`: its local name, the service it names or why it names none.
    includes: Vec<Included>,
    /// The files read, normalized.
    files: BTreeSet<PathBuf>,
    /// For a service defined in a file under a `service` directory of [`service_roots`], the position of that
    /// directory: a later component's definition overrides an earlier one, as Java's lookup does.
    ranks: BTreeMap<String, usize>,
    /// The files read by the prefix they give their services ([`service_prefix`]), with the names they define: the
    /// files of one path in every `service` directory are one group, which a reload reads again when one of them changed
    /// (plans/archive/High-Level-Review.md HL-015).
    groups: BTreeMap<String, Group>,
}

/// The files of one service prefix and the names they define, their `service-include` local names among them.
#[derive(Clone, Default)]
struct Group {
    files: BTreeSet<PathBuf>,
    names: BTreeSet<String>,
}

/// A `service-include` as read: the local name, the service it names or why it names none, the group of the file that
/// has it, and the files it was followed through, so a change to one of them follows it again.
#[derive(Clone)]
struct Included {
    local: String,
    target: Result<String, String>,
    group: String,
    include: ServiceInclude,
    through: Vec<PathBuf>,
}

#[derive(Clone)]
struct ServiceInclude {
    prefix: String,
    verb: String,
    noun: String,
    location: String,
}

#[derive(Default)]
struct Shared {
    current: RwLock<Arc<Registry>>,
    /// Held while the registry is built or a file is merged in, so two loads do not each replace the other's.
    load: Mutex<()>,
}

/// The entered context's factory and its registry, or an error when no context is entered.
fn entered() -> Result<Arc<Shared>, Error> {
    ExecutionContext::with_current(|ctx| registry_of(ctx.factory()))
        .ok_or_else(|| Error::new("no execution context is entered; service definitions belong to its factory"))
}

fn registry_of(factory: &ExecutionContextFactory) -> Arc<Shared> {
    factory.extension::<Shared>(|_| Shared::default())
}

/// True once `factory` has read a service file, after which a rust service location registered on it would not be seen
/// by the definitions already read.
pub(crate) fn definitions_read(factory: &ExecutionContextFactory) -> bool {
    !snapshot(&factory.extension::<Shared>(|_| Shared::default()))
        .loaded
        .files
        .is_empty()
}

fn snapshot(shared: &Shared) -> Arc<Registry> {
    Arc::clone(&read(&shared.current))
}

fn replace(shared: &Shared, registry: Registry) {
    *write(&shared.current) = Arc::new(registry);
}

#[cfg(test)]
pub(crate) fn is_registered(name: &str) -> bool {
    find(name).is_some()
}

const MSG_REQUIRED: &str = "Please enter a value";
const MSG_NUMBER: &str = "Please enter a valid number";
const MSG_NUMBER_INT: &str = "Please enter a valid whole number";
const MSG_DIGITS: &str = "Please enter only numbers (digits)";
const MSG_LETTERS: &str = "Please enter only letters";
const MSG_EMAIL: &str = "Please enter a valid email address";
const MSG_URL: &str = "Please enter a valid URL";
const PATTERN_DIGITS: &str = r"^\d*$";
const PATTERN_LETTERS: &str = "^[a-zA-Z]*$";
const PATTERN_EMAIL: &str = r#"^(([^<>()\[\]\\.,;:\s@"]+(\.[^<>()\[\]\\.,;:\s@"]+)*)|(".+"))@((\[[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}])|(([a-zA-Z\-0-9]+\.)+[a-zA-Z]{2,}))$"#;
const PATTERN_URL: &str = r"((([A-Za-z]{3,9}:(?:\/\/)?)(?:[\-;:&=\+\$,\w]+@)?[A-Za-z0-9\.\-]+|(?:www\.|[\-;:&=\+\$,\w]+@)[A-Za-z0-9\.\-]+)((?:\/[\+~%\/\.\w\-_]*)?\??(?:[\-\+=&;%@\.\w_]*)#?(?:[\.\!\/\\\w]*))?)";

/// A check of a field's value made before a submit. qvt writes it as a JavaScript expression over `value`
/// ([`ClientRule::js`]); tui sends it as data ([`ClientRule::json`]) that the terminal client checks itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientRule {
    Required,
    Number,
    Integer,
    /// A JavaScript regular expression that must match somewhere in a value that is not empty.
    Pattern(String),
    /// A number between the bounds that are set.
    Range {
        min: Option<String>,
        min_eq: bool,
        max: Option<String>,
        max_eq: bool,
    },
}

impl ClientRule {
    /// The rule as qvt checks it. The helpers are called as `$mq`, the name the server-static qvt scope has and the
    /// name the merged qvt mode's browser global has, so one rule text works in both modes. They read a number as the
    /// user's locale writes it; the value of a `number_input` (`<input type="number">`) is `65000.5` in every locale, so
    /// its rules read that.
    pub(crate) fn js(&self, number_input: bool) -> String {
        let parse = if number_input {
            "Number(value)"
        } else {
            "$mq.parseNumber(value)"
        };
        match self {
            Self::Required => "!!value".to_string(),
            Self::Number if number_input => r"!value || /^-?(\d+\.?\d*|\.\d+)$/.test(value)".to_string(),
            Self::Number => "!value || $mq.isStringNumber(value)".to_string(),
            Self::Integer if number_input => r"!value || /^-?\d+$/.test(value)".to_string(),
            Self::Integer => "!value || $mq.isStringInteger(value)".to_string(),
            Self::Pattern(pattern) => format!("!value || /{pattern}/.test(value)"),
            Self::Range {
                min,
                min_eq,
                max,
                max_eq,
            } => {
                let mut compare = String::new();
                if let Some(min) = min {
                    compare.push_str(&format!(" && {parse} {} {min}", if *min_eq { ">=" } else { ">" }));
                }
                if let Some(max) = max {
                    compare.push_str(&format!(" && {parse} {} {max}", if *max_eq { "<=" } else { "<" }));
                }
                format!("!value || (!Number.isNaN({parse}){compare})")
            }
        }
    }

    /// The rule as tui sends it: `{kind}` with `pattern`, or `min`/`minEq`/`max`/`maxEq` for a range.
    pub(crate) fn json(&self) -> serde_json::Value {
        match self {
            Self::Required => serde_json::json!({"kind": "required"}),
            Self::Number => serde_json::json!({"kind": "number"}),
            Self::Integer => serde_json::json!({"kind": "integer"}),
            Self::Pattern(pattern) => serde_json::json!({"kind": "pattern", "pattern": pattern}),
            Self::Range {
                min,
                min_eq,
                max,
                max_eq,
            } => serde_json::json!({"kind": "range", "min": min, "minEq": min_eq, "max": max, "maxEq": max_eq}),
        }
    }
}

/// The in-parameters of `def` as a call takes them: merged by name in the order written, with its `auto-parameters`
/// expanded by the entity facade of the context entered (kept on the definition); where they cannot be expanded (no
/// facade), the declared ones merged by name. A name is there once: with `implements`, the definition's own list may
/// hold a name twice, a parameter written after an `auto-parameters` kept for the expansion to merge.
#[must_use]
pub fn merged_in_params(def: &ServiceDef) -> Arc<[ParamDef]> {
    let facade = super::validate::current_facade();
    super::validate::declared_in(def, facade.as_ref())
        .unwrap_or_else(|_| super::validate::merged_fallback(&def.in_params, &def.expanded_in))
}

/// [`merged_in_params`] of the out-parameters, kept on the definition as they are.
#[must_use]
pub fn merged_out_params(def: &ServiceDef) -> Arc<[ParamDef]> {
    match super::validate::expanded_out(def) {
        super::validate::OutParams::Expanded(params) => params,
        // none to expand, or not expanded (no facade): merged by name
        super::validate::OutParams::Declared(params) => super::validate::merged_fallback(params, &def.expanded_out),
    }
}

/// `FormInstance.getFieldValidationJsRules` for a service parameter: each rule the browser checks with its message,
/// not localized yet. None when the service or parameter is not there.
pub fn input_rules(service: &str, parameter: &str) -> Option<Vec<(ClientRule, String)>> {
    let def = find(service)?;
    let params = merged_in_params(&def);
    let param = params.iter().find(|param| param.name == parameter)?;
    let mut rules: Vec<(ClientRule, String)> = Vec::new();
    let mut push = |rule: ClientRule, message: &str| rules.push((rule, message.to_string()));
    let pattern = |text: &str| ClientRule::Pattern(text.to_string());
    if param.required == Required::True {
        push(ClientRule::Required, MSG_REQUIRED);
    }
    let mut found_number = false;
    for check in &param.checks {
        match check {
            Check::NumberInteger if !found_number => {
                push(ClientRule::Integer, MSG_NUMBER_INT);
                found_number = true;
            }
            Check::NumberDecimal if !found_number => {
                push(ClientRule::Number, MSG_NUMBER);
                found_number = true;
            }
            Check::TextDigits if !found_number => {
                push(pattern(PATTERN_DIGITS), MSG_DIGITS);
                found_number = true;
            }
            Check::TextLetters => push(pattern(PATTERN_LETTERS), MSG_LETTERS),
            Check::TextEmail => push(pattern(PATTERN_EMAIL), MSG_EMAIL),
            Check::TextUrl => push(pattern(PATTERN_URL), MSG_URL),
            Check::Matches { regexp, message } => push(pattern(regexp), message),
            Check::NumberRange {
                min,
                min_eq,
                max,
                max_eq,
                message,
            } => {
                let min = min.clone().filter(|text| !text.is_empty());
                let max = max.clone().filter(|text| !text.is_empty());
                let message = message
                    .clone()
                    .filter(|text| !text.is_empty())
                    .unwrap_or_else(|| match (&min, &max) {
                        (Some(min), Some(max)) => format!("Enter a number between {min} and {max}"),
                        (Some(min), None) => format!("Enter a number greater than {min}"),
                        (None, Some(max)) => format!("Enter a number less than {max}"),
                        (None, None) => MSG_NUMBER.to_string(),
                    });
                push(
                    ClientRule::Range {
                        min,
                        min_eq: *min_eq,
                        max,
                        max_eq: *max_eq,
                    },
                    &message,
                );
            }
            _ => {}
        }
    }
    let java_type = param.java_type.as_str();
    if !found_number {
        if ["BigInteger", "Long", "Integer"]
            .iter()
            .any(|suffix| java_type.ends_with(suffix))
        {
            push(ClientRule::Integer, MSG_NUMBER_INT);
        } else if ["BigDecimal", "Double", "Float", "Number"]
            .iter()
            .any(|suffix| java_type.ends_with(suffix))
        {
            push(ClientRule::Number, MSG_NUMBER);
        }
    }
    Some(rules)
}

/// What a form field shows of an input parameter's rules: the classes the macros turn into input attributes.
pub struct ParamHints {
    pub classes: Vec<&'static str>,
    pub regexp: Option<(String, String)>,
}

/// The validation hints of input parameter `parameter` of `service`, as `getFieldValidationClasses` reads them.
pub fn input_hints(service: &str, parameter: &str) -> Option<ParamHints> {
    let def = find(service)?;
    let params = merged_in_params(&def);
    let param = params.iter().find(|param| param.name == parameter)?;
    let mut classes = Vec::new();
    if param.required == Required::True {
        classes.push("required");
    }
    let mut regexp = None;
    for check in &param.checks {
        match check {
            Check::NumberInteger | Check::NumberDecimal if !classes.contains(&"number") => classes.push("number"),
            Check::TextEmail => classes.push("email"),
            Check::TextUrl => classes.push("url"),
            Check::TextDigits => classes.push("digits"),
            Check::CreditCard { .. } => classes.push("creditcard"),
            Check::Matches {
                regexp: pattern,
                message,
            } if regexp.is_none() => {
                regexp = Some((pattern.clone(), message.clone()));
            }
            _ => {}
        }
    }
    let java_type = param.java_type.as_str();
    if [
        "BigDecimal",
        "BigInteger",
        "Long",
        "Integer",
        "Double",
        "Float",
        "Number",
    ]
    .iter()
    .any(|suffix| java_type.ends_with(suffix))
        && !classes.contains(&"number")
    {
        classes.push("number");
    }
    Some(ParamHints { classes, regexp })
}

thread_local! {
    /// The service names looked up on this thread while something records them, innermost last
    /// ([`recording_lookups`]).
    static LOOKUPS: std::cell::RefCell<Vec<BTreeSet<String>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Run `work`, answering with it every service name [`find`] was asked for on this thread meanwhile, found or not (a
/// name not defined yet decides a form too, as an implicit entity-auto one). A screen keeps them with what it generated,
/// so a service reload makes again only the screens that looked up a service it changed (plans/archive/High-Level-Review.md
/// HL-015). A recording inside another adds its names to the outer one too.
pub(crate) fn recording_lookups<R>(work: impl FnOnce() -> R) -> (R, BTreeSet<String>) {
    struct Recording;
    impl Drop for Recording {
        fn drop(&mut self) {
            LOOKUPS.with(|lookups| {
                let mut lookups = lookups.borrow_mut();
                if let Some(names) = lookups.pop() {
                    if let Some(outer) = lookups.last_mut() {
                        outer.extend(names);
                    }
                }
            });
        }
    }
    LOOKUPS.with(|lookups| lookups.borrow_mut().push(BTreeSet::new()));
    let recording = Recording;
    let result = work();
    let names = LOOKUPS.with(|lookups| lookups.borrow().last().cloned().unwrap_or_default());
    drop(recording);
    (result, names)
}

fn note_lookup(name: &str) {
    LOOKUPS.with(|lookups| {
        if let Some(names) = lookups.borrow_mut().last_mut() {
            if !names.contains(name) {
                names.insert(name.to_string());
            }
        }
    });
}

/// The verbs of a service that only reads by its name. `setup` is not one: a setup service may write (a personal key,
/// an ACME name), and one that only fills the context says `read-only="true"` (Big-Reviews1 B1-8).
const READING_VERBS: [&str; 3] = ["get", "find", "search"];

/// Whether a call of the service `name` only reads: its verb is get, find or search, or its definition says
/// `read-only="true"`. What a server-static screen's report takes for no side effect, and what Assist may open
/// (`screen::reads`).
pub fn reads_only(name: &str) -> bool {
    // `a.b.Services.get#Thing` and the entity-auto `find#a.b.Thing` both have their verb before the `#`
    let head = name.split_once('#').map_or(name, |(head, _)| head);
    let verb = head.rsplit('.').next().unwrap_or(head);
    READING_VERBS.contains(&verb) || find(name).is_some_and(|def| def.read_only)
}

/// A service of the entered context's factory, or of the service overlay held on this thread (`super::overlay`).
/// `None` when it is not defined or no context is entered.
pub fn find(name: &str) -> Option<Arc<ServiceDef>> {
    note_lookup(name);
    // a service file's unsaved or proposed text held on this thread (F14)
    if let Some(overlaid) = super::overlay::find(name) {
        return overlaid;
    }
    let shared = entered().ok()?;
    if let Some(def) = snapshot(&shared).services.get(name) {
        return Some(Arc::clone(def));
    }
    load_by_name(&shared, name)
}

/// The registered name of a service, as Java's `isServiceDefined` takes it: the name itself, or for a name
/// with no `#` the combined form split at its first capital (`a.b.C.initPartyConfig` is `a.b.C.init#PartyConfig`).
/// `None` when neither is a service.
pub(crate) fn defined_name(name: &str) -> Option<String> {
    if find(name).is_some() {
        return Some(name.to_string());
    }
    if name.contains('#') {
        return None;
    }
    let (path, verb_noun) = name.rsplit_once('.')?;
    let split = verb_noun.find(|ch: char| ch.is_ascii_uppercase())?;
    if split == 0 {
        return None;
    }
    let (verb, noun) = verb_noun.split_at(split);
    let candidate = format!("{path}.{verb}#{noun}");
    find(&candidate).map(|_| candidate)
}

/// Why `name` (or its combined camel-case form, as [`defined_name`] reads it) did not register, when its
/// file was read and the service failed there: the registration failures that name it.
pub(crate) fn registration_failures(name: &str) -> Vec<String> {
    let Ok(shared) = entered() else {
        return Vec::new();
    };
    let mut names = vec![name.to_string()];
    if let Some((path, verb_noun)) = name.rsplit_once('.').filter(|_| !name.contains('#')) {
        if let Some(split) = verb_noun
            .find(|ch: char| ch.is_ascii_uppercase())
            .filter(|split| *split > 0)
        {
            let (verb, noun) = verb_noun.split_at(split);
            names.push(format!("{path}.{verb}#{noun}"));
        }
    }
    snapshot(&shared)
        .failures
        .iter()
        .filter(|failure| names.iter().any(|name| failure.contains(&format!("service {name} "))))
        .cloned()
        .collect()
}

/// Java's lookup by name: `a.b.C.verb#noun` is defined in `service/a/b/C.xml` of the framework or a
/// component, the first that has the file. Only that file, and the files it includes, are read, and their services
/// are merged into the registry.
fn load_by_name(shared: &Shared, name: &str) -> Option<Arc<ServiceDef>> {
    let path = service_file_of(name)?;
    let _loading = lock(&shared.load);
    // Another thread may have merged the file while this one waited.
    let current = snapshot(shared);
    if let Some(def) = current.services.get(name) {
        return Some(Arc::clone(def));
    }
    if current.searched.contains(&path) || current.loaded.files.contains(&normalize(&path)) {
        return None;
    }
    let mut next = Registry::clone(&current);
    if let Err(err) = next.merge(std::slice::from_ref(&path)) {
        tracing::warn!(error = %err, path = %path.display(), "could not read the service file for {name}");
        return None;
    }
    next.searched.insert(path);
    next.merge_implemented();
    let found = next.services.get(name).cloned();
    replace(shared, next);
    found
}

/// A file that defines `name`, `service/a/b/C.xml` for `a.b.C.verb#noun`, in the framework or the first component with
/// it, else a conf's `service-file` of that path under a `service` directory (a component's test conf may name a file
/// of its `test/service`, as Java's service-file does). Reading it reads the files of the same path in the other
/// components too (see [`load_file`]).
fn service_file_of(name: &str) -> Option<PathBuf> {
    let path_name = name.split('#').next()?;
    let (file, _) = path_name.rsplit_once('.')?;
    let relative = format!("{}.xml", file.replace('.', "/"));
    service_roots()
        .iter()
        .map(|root| root.join(&relative))
        .find(|candidate| moqui_lib::vfs::is_file(candidate))
        .or_else(|| {
            configured_paths()
                .ok()?
                .into_iter()
                .find(|path| service_prefix(path) == file && moqui_lib::vfs::is_file(path))
        })
}

/// The `service` directories of the framework and then each component, in Java's search order: the classpath first,
/// then the components, a later one overriding an earlier. Normalized, each once.
fn service_roots() -> Vec<PathBuf> {
    let Some(factory) = ExecutionContext::with_current(|ctx| Arc::clone(ctx.factory())) else {
        return Vec::new();
    };
    let mut roots: Vec<PathBuf> = Vec::new();
    let components = factory.components();
    let dirs = std::iter::once(factory.framework_component_dir().to_path_buf())
        .chain(components.iter().map(|info| info.location.clone()));
    for dir in dirs {
        let root = normalize(&dir.join("service"));
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    roots
}

/// Java's `getKnownServiceNames`: the services of the `service-file` locations and of every `.xml` file under each
/// component's `service` directory (not `.secas.xml`, `.emecas.xml` or `.rest.xml`), read but not registered. A file
/// that does not parse is logged and skipped.
pub(crate) fn service_names_in_files() -> Vec<String> {
    let mut names = BTreeSet::new();
    let roots = service_roots();
    if let Ok(paths) = configured_paths() {
        for path in paths {
            let path = normalize(&path);
            match roots.iter().find_map(|root| path.strip_prefix(root).ok()) {
                Some(relative) => names_in_file(&path, relative, &mut names),
                None => tracing::warn!(
                    "Service file {} is not in a service directory, its services are not listed",
                    path.display()
                ),
            }
        }
    }
    for root in roots.iter().skip(1) {
        names_in_dir(root, root, &mut names);
    }
    names.into_iter().collect()
}

fn names_in_dir(root: &Path, dir: &Path, names: &mut BTreeSet<String>) {
    let Ok(read) = moqui_lib::vfs::read_dir(dir) else {
        return;
    };
    for entry in read {
        let path = entry.path();
        let file_name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        if entry.is_dir() {
            names_in_dir(root, &path, names);
        } else if file_name.ends_with(".xml")
            && ![".secas.xml", ".emecas.xml", ".gitecas.xml", ".rest.xml"]
                .iter()
                .any(|suffix| file_name.ends_with(suffix))
        {
            if let Ok(relative) = path.strip_prefix(root) {
                names_in_file(&path, relative, names);
            }
        }
    }
}

/// The service names a file held when it was last read for [`names_in_file`], by path: its modification time and length,
/// and the names. A screen that lists the known services reads every service file on each render otherwise (Artifact
/// Stats asked twice a render, 36 ms each, plans/archive/Profiling2.md R53).
type FileNames = (std::time::SystemTime, u64, Arc<Vec<String>>);
static FILE_NAMES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, FileNames>>> =
    std::sync::LazyLock::new(Default::default);

/// The names of the `service` and `service-include` elements of the file at `relative` in a `service` directory, read
/// again only when the file's modification time or length changed since the last read.
fn names_in_file(path: &Path, relative: &Path, names: &mut BTreeSet<String>) {
    // a file built into the binary (moqui_lib::vfs) does not change while the process runs
    let stamp = std::fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok().map(|modified| (modified, meta.len())))
        .or_else(|| moqui_lib::vfs::is_from_overlay(path).then_some((std::time::UNIX_EPOCH, 0)));
    if let Some((modified, len)) = stamp {
        let held = moqui_lib::sync::lock(&FILE_NAMES)
            .get(path)
            .filter(|(at, size, _)| *at == modified && *size == len)
            .map(|(_, _, held)| Arc::clone(held));
        if let Some(held) = held {
            names.extend(held.iter().cloned());
            return;
        }
    }
    let read = read_names_in_file(path, relative);
    names.extend(read.iter().cloned());
    if let Some((modified, len)) = stamp {
        moqui_lib::sync::lock(&FILE_NAMES).insert(path.to_path_buf(), (modified, len, Arc::new(read)));
    }
}

fn read_names_in_file(path: &Path, relative: &Path) -> Vec<String> {
    let root = match MNode::parse_file(path) {
        Ok(root) => root,
        Err(err) => {
            tracing::error!(error = %err, "Could not read service file {} for the known service names", path.display());
            return Vec::new();
        }
    };
    if !root.has_name("services") {
        return Vec::new();
    }
    let prefix = relative.with_extension("").to_string_lossy().replace(['/', '\\'], ".");
    let mut names = Vec::new();
    for child in root.child_iter() {
        if matches!(&*child.name_rc(), "service" | "service-include") {
            let verb = child.attribute("verb").unwrap_or_default();
            let noun = child.attribute("noun").unwrap_or_default();
            names.push(service_name(&prefix, &verb, &noun));
        }
    }
    names
}

/// The names of the services registered with the entered context's factory, without `#`, as a SECA rule's service name
/// is matched (`seca`): read once for every rule a load checks, not a copy of each definition. Empty with no context.
pub(crate) fn registered_plain_names() -> HashSet<String> {
    entered().map_or_else(
        |_| HashSet::new(),
        |shared| {
            snapshot(&shared)
                .services
                .keys()
                .map(|name| name.replace('#', ""))
                .collect()
        },
    )
}

/// Every service registered with the entered context's factory, by name. Type generation reads these.
///
/// # Errors
///
/// Returns an error when no context is entered.
pub fn registered() -> Result<Vec<ServiceDef>, Error> {
    Ok(snapshot(&*entered()?)
        .services
        .values()
        .map(|def| ServiceDef::clone(def))
        .collect())
}

/// The services `paths` define, and the registration failures, without registering them.
///
/// # Errors
///
/// Returns an error when a file cannot be read.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn definitions_in(paths: &[PathBuf]) -> Result<(Vec<ServiceDef>, Vec<String>), Error> {
    let registry = build(paths)?;
    Ok((
        registry.services.into_values().map(Arc::unwrap_or_clone).collect(),
        registry.failures,
    ))
}

/// Register the configured service files with the entered context's factory.
///
/// # Errors
///
/// Returns an error when no context is entered or a file cannot be read.
pub fn load_definitions() -> Result<(), Error> {
    lint(&[])?;
    Ok(())
}

/// Register `paths`, or the configured service files when `paths` is empty, with the entered
/// context's factory, replacing what it had. Returns the registration failures.
///
/// # Errors
///
/// Returns an error when no context is entered or a file cannot be read.
pub fn lint(paths: &[PathBuf]) -> Result<Vec<String>, Error> {
    if paths.is_empty() {
        let configured = configured_paths()?;
        install(&configured)?;
    } else {
        install(paths)?;
    }
    Ok(snapshot(&*entered()?).failures.clone())
}

/// Registration failures for `paths`, or the configured service files when `paths` is empty,
/// without changing the services that are registered.
///
/// # Errors
///
/// Returns an error when a file cannot be read.
pub fn check(paths: &[PathBuf]) -> Result<Vec<String>, Error> {
    Ok(check_with_notes(paths)?.0)
}

/// [`check`], and what is worth a line but is no failure: the services whose Rust function was not found here
/// ([`functions_not_found`]). This is what `moqui lint` runs.
///
/// # Errors
///
/// Returns an error when a file cannot be read.
pub fn check_with_notes(paths: &[PathBuf]) -> Result<(Vec<String>, Vec<String>), Error> {
    if paths.is_empty() {
        let registry = build(&configured_paths()?)?;
        let notes = functions_not_found(&registry);
        let mut failures = registry.failures;
        failures.extend(comment_failures(&registry.loaded.files));
        return Ok((failures, notes));
    }
    // The files given, then the files of the services they implement, found by name as a server finds them (an
    // interface of another file, such as the framework's EmailServices.xml): only the failures of the given files'
    // services, and of the files themselves, are theirs to report.
    let mut registry = build(paths)?;
    let own = registry.failures.clone();
    let notes = functions_not_found(&registry);
    let comments = comment_failures(&registry.loaded.files);
    let names: Vec<String> = registry
        .loaded
        .defined
        .keys()
        .cloned()
        .chain(registry.loaded.includes.iter().map(|included| included.local.clone()))
        .collect();
    registry.merge_implemented();
    let failures = registry
        .failures
        .into_iter()
        .filter(|failure| {
            own.contains(failure) || names.iter().any(|name| failure.contains(&format!("service {name} ")))
        })
        .chain(comments)
        .collect();
    Ok((failures, notes))
}

/// The services of `registry` whose Rust function is not there, which a boot for the artifacts alone reads as any other
/// ([`load_service`]): each by name when its crate is linked here, so the name is likely wrong, and one line for all of a
/// crate that is not.
fn functions_not_found(registry: &Registry) -> Vec<String> {
    let mut notes = Vec::new();
    let mut unlinked: BTreeMap<&str, usize> = BTreeMap::new();
    for def in registry.services.values() {
        let missing = def.kind == ServiceKind::Rust
            && def.rust_fn.is_none()
            && super::rust_services::missing_feature(&def.location).is_none();
        if !missing {
            continue;
        }
        let of_crate = def.location.split("::").next().unwrap_or_default();
        if super::rust_services::has_crate(of_crate) {
            notes.push(format!(
                "note: service {} rust location {}: its function was not found here",
                def.name, def.location
            ));
        } else {
            *unlinked.entry(of_crate).or_default() += 1;
        }
    }
    notes.extend(unlinked.iter().map(|(name, count)| {
        format!(
            "note: the crate {name} is not linked here, so the functions of its {count} service(s) were not looked up"
        )
    }));
    notes
}

/// The comments of `files` that hold `--`, which this reader takes and other XML parsers refuse the file for
/// ([`moqui_lib::node::malformed_comments`]), one failure per comment. A file that cannot be read again is skipped:
/// reading it for the registry already reported it.
fn comment_failures(files: &BTreeSet<PathBuf>) -> Vec<String> {
    let mut failures = Vec::new();
    for path in files {
        let Ok(text) = moqui_lib::vfs::read_to_string(path) else {
            continue;
        };
        for line in moqui_lib::node::malformed_comments(&text) {
            failures.push(format!(
                "{}:{line} a comment holds `--` (or opens another `<!--` before it ends), which other XML parsers \
                 refuse the file for",
                path.display()
            ));
        }
    }
    failures
}

/// What [`reload`] changed for the service files it was given (plans/archive/design-dev-aide.md 6.1, F3).
#[derive(Clone, Debug, Default)]
pub struct ServiceReload {
    /// Services of the changed files that the registry did not define before.
    pub added: Vec<String>,
    /// Services of the changed files that the registry defined before and no longer does.
    pub removed: Vec<String>,
    /// How many services the changed files define now.
    pub defined: usize,
    /// The registration failures of the changed files and their services.
    pub failures: Vec<String>,
    /// The services resolved again, which may have changed: those the changed files define or defined, and every
    /// service that implements or includes one of them, transitively. A screen that looked one up is made again.
    pub resolved: Vec<String>,
    /// How long each part of the reload took (plans/archive/High-Level-Review.md HL-015).
    pub phases: ReloadPhases,
}

/// The time each part of a [`reload`] took, and how many files it read.
#[derive(Clone, Debug, Default)]
pub struct ReloadPhases {
    /// Collecting the configured, loaded and changed paths.
    pub collect: Duration,
    /// Reading and parsing the files.
    pub load: Duration,
    /// Resolving the services (includes, `implements`).
    pub resolve: Duration,
    /// Files read.
    pub files: usize,
    /// Services resolved again.
    pub resolved: usize,
}

/// What a [`Registry::merge`] did: the time it took to read its files and to resolve, the files it read and the
/// services it resolved again.
#[derive(Clone, Debug, Default)]
struct MergeTimes {
    load: Duration,
    resolve: Duration,
    files: usize,
    resolved: BTreeSet<String>,
}

/// Read the changed service files again and swap the registry they change in (plans/archive/High-Level-Review.md HL-015). Each
/// changed file's group is read again, the files of its path in every `service` directory (as a boot reads them, so a
/// later component still overrides), and only the services those files define or defined are resolved again, with
/// every service that implements or includes one of them, transitively; the others keep their resolved definitions.
/// Inline actions compile anew from their new text. Calls in flight keep the definitions they have. Answers what
/// changed for `changed`.
///
/// # Errors
///
/// Returns an error when no context is entered.
pub fn reload(changed: &[PathBuf]) -> Result<ServiceReload, Error> {
    reload_parsed(changed, Vec::new())
}

/// [`reload`] with `parsed`, the changed files the caller parsed already (to check them), so they are not read twice.
///
/// # Errors
///
/// As [`reload`].
pub fn reload_parsed(changed: &[PathBuf], parsed: Vec<(PathBuf, MNode)>) -> Result<ServiceReload, Error> {
    let started = std::time::Instant::now();
    let shared = entered()?;
    let _loading = lock(&shared.load);
    let before = snapshot(&shared);
    let Rebuilt {
        registry,
        times,
        changed,
        prefixes,
        collected,
    } = rebuilt(&before, changed, parsed, started)?;
    let names_of = |registry: &Registry| -> BTreeSet<String> {
        prefixes
            .iter()
            .filter_map(|prefix| registry.loaded.groups.get(prefix))
            .flat_map(|group| group.names.iter())
            .filter(|name| registry.loaded.defined.contains_key(*name))
            .cloned()
            .collect()
    };
    let now = names_of(&registry);
    let was = names_of(&before);
    let mut report = ServiceReload {
        defined: now.len(),
        // A group not read before (its services are found by name on first use) adds nothing new: its services are
        // only read now.
        added: now
            .iter()
            .filter(|name| {
                !before.loaded.defined.contains_key(*name)
                    && prefixes
                        .iter()
                        .any(|prefix| before.loaded.groups.contains_key(prefix) && name_prefix(name) == prefix)
            })
            .cloned()
            .collect(),
        removed: was
            .iter()
            .filter(|name| !registry.loaded.defined.contains_key(*name))
            .cloned()
            .collect(),
        ..ServiceReload::default()
    };
    report.failures = failures_of(&registry, &changed, &now);
    report.phases = ReloadPhases {
        collect: collected,
        load: times.load,
        resolve: times.resolve,
        files: times.files,
        resolved: times.resolved.len(),
    };
    report.resolved = times.resolved.into_iter().collect();
    replace(&shared, registry);
    Ok(report)
}

/// The registration failures of `registry` that name one of the `changed` files or a service of `names`.
fn failures_of(registry: &Registry, changed: &[PathBuf], names: &BTreeSet<String>) -> Vec<String> {
    let displays: Vec<String> = changed.iter().map(|path| path.display().to_string()).collect();
    registry
        .failures
        .iter()
        .filter(|failure| {
            displays.iter().any(|display| failure.contains(display.as_str()))
                || names.iter().any(|name| failure.contains(&format!("service {name} ")))
        })
        .cloned()
        .collect()
}

/// What the service files of an overlay define (plans/archive/design-dev-aide.md F14, for services): each service of the
/// files' groups as a reload of them would resolve it, and each that implements or includes one of them, transitively;
/// `None` for one the groups defined before and do not now. The registry is not changed.
pub(crate) struct OverlaidDefinitions {
    pub services: BTreeMap<String, Option<Arc<ServiceDef>>>,
    /// The services the files define, by name.
    pub defined: BTreeSet<String>,
    /// The registration failures of the files and their services.
    pub failures: Vec<String>,
}

/// [`OverlaidDefinitions`] of `parsed` (each service file's path and its text parsed), over the entered context's
/// registry as it is now. A file need not be on the disk: a buffer's new file defines its services too.
///
/// # Errors
///
/// Returns an error when no context is entered.
pub(crate) fn overlaid_definitions(parsed: Vec<(PathBuf, MNode)>) -> Result<OverlaidDefinitions, Error> {
    let shared = entered()?;
    let before = snapshot(&shared);
    let changed: Vec<PathBuf> = parsed.iter().map(|(path, _)| path.clone()).collect();
    let Rebuilt {
        mut registry,
        times,
        changed,
        prefixes,
        ..
    } = rebuilt(&before, &changed, parsed, std::time::Instant::now())?;
    // a service of the files that implements one of a file not read yet: as a lookup by name reads it
    registry.merge_implemented();
    let defined: BTreeSet<String> = prefixes
        .iter()
        .filter_map(|prefix| registry.loaded.groups.get(prefix))
        .flat_map(|group| group.names.iter())
        .filter(|name| registry.loaded.defined.contains_key(*name) || registry.services.contains_key(*name))
        .cloned()
        .collect();
    let services = times
        .resolved
        .iter()
        .map(|name| (name.clone(), registry.services.get(name).cloned()))
        .collect();
    Ok(OverlaidDefinitions {
        services,
        failures: failures_of(&registry, &changed, &defined),
        defined,
    })
}

/// A registry with changed service files read again ([`reload_parsed`]), before it is swapped in.
struct Rebuilt {
    registry: Registry,
    times: MergeTimes,
    /// The changed files, normalized.
    changed: Vec<PathBuf>,
    /// The service prefixes of the changed files: their groups.
    prefixes: BTreeSet<String>,
    /// How long collecting the paths took.
    collected: Duration,
}

/// `before` with the groups of `changed` read again: their files, failures, services and includes left out, then the
/// files of each group and the changed files read (from `parsed` where it has them, so a changed file need not be on
/// the disk), and the services they define or defined resolved again with what implements or includes them.
fn rebuilt(
    before: &Registry,
    changed: &[PathBuf],
    parsed: Vec<(PathBuf, MNode)>,
    started: std::time::Instant,
) -> Result<Rebuilt, Error> {
    let changed: Vec<PathBuf> = changed.iter().map(|path| normalize(path)).collect();
    let prefixes: BTreeSet<String> = changed.iter().map(|path| service_prefix(path)).collect();
    let mut parsed: HashMap<PathBuf, MNode> = parsed
        .into_iter()
        .map(|(path, root)| (normalize(&path), root))
        .collect();
    // The registry as it was, less what the changed groups read: their files, failures, services and includes.
    let mut registry = Registry::clone(before);
    let mut seeds = BTreeSet::new();
    let mut paths = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for prefix in &prefixes {
        let Some(group) = registry.loaded.groups.remove(prefix) else {
            continue;
        };
        for file in &group.files {
            registry.loaded.files.remove(file);
            if seen.insert(file.clone()) && (moqui_lib::vfs::is_file(file) || parsed.contains_key(file)) {
                paths.push(file.clone());
            }
        }
        registry.loaded.failures.retain(|(file, _)| !group.files.contains(file));
        for name in &group.names {
            registry.loaded.defined.remove(name);
            registry.loaded.ranks.remove(name);
        }
        registry.loaded.includes.retain(|include| &include.group != prefix);
        seeds.extend(group.names);
    }
    for file in &changed {
        if seen.insert(file.clone()) && (moqui_lib::vfs::is_file(file) || parsed.contains_key(file)) {
            paths.push(file.clone());
        }
    }
    let collected = started.elapsed();
    let times = registry.merge_parsed(&paths, &mut parsed, seeds)?;
    Ok(Rebuilt {
        registry,
        times,
        changed,
        prefixes,
        collected,
    })
}

/// The prefix of a service name: before its last `.` ahead of the `#` (`a.b.C` of `a.b.C.verb#d.Noun`), empty for
/// none.
fn name_prefix(name: &str) -> &str {
    let head = name.split('#').next().unwrap_or(name);
    head.rsplit_once('.').map_or("", |(prefix, _)| prefix)
}

fn install(paths: &[PathBuf]) -> Result<(), Error> {
    let shared = entered()?;
    let _loading = lock(&shared.load);
    replace(&shared, build(paths)?);
    Ok(())
}

fn build(paths: &[PathBuf]) -> Result<Registry, Error> {
    let mut registry = Registry::default();
    registry.merge(paths)?;
    Ok(registry)
}

impl Registry {
    /// Read `paths` and the files they include, those not read already, and resolve the services again. A service
    /// resolved before keeps its definition, unless a new file defines a service of the same name: then all resolve again.
    fn merge(&mut self, paths: &[PathBuf]) -> Result<MergeTimes, Error> {
        self.merge_parsed(paths, &mut HashMap::new(), BTreeSet::new())
    }

    /// [`Self::merge`], taking a file's root from `parsed` instead of reading it when it is there. `seeds` are names
    /// whose definitions changed or went (a reload's), resolved again with those the files define now and everything
    /// that implements or includes one of them, transitively (plans/archive/High-Level-Review.md HL-015); every other service
    /// resolved before keeps its definition.
    fn merge_parsed(
        &mut self,
        paths: &[PathBuf],
        parsed: &mut HashMap<PathBuf, MNode>,
        mut seeds: BTreeSet<String>,
    ) -> Result<MergeTimes, Error> {
        let started = std::time::Instant::now();
        let mut includes = Vec::new();
        let mut added = Vec::new();
        let mut pending: Vec<PathBuf> = paths.to_vec();
        let roots = service_roots();
        let files_before = self.loaded.files.clone();
        while let Some(path) = pending.pop() {
            load_file(
                &path,
                &roots,
                &mut self.loaded,
                &mut includes,
                &mut pending,
                &mut added,
                parsed,
            )?;
        }
        let read: BTreeSet<PathBuf> = self.loaded.files.difference(&files_before).cloned().collect();
        // an include read before that was followed through a file read now may name another service
        for included in &mut self.loaded.includes {
            if included.through.iter().any(|file| read.contains(file)) {
                let mut through = Vec::new();
                included.target = follow_include(&included.include, &[], 0, &mut through);
                included.through = through;
                seeds.insert(included.local.clone());
            }
        }
        for include in includes {
            let local = service_name(&include.prefix, &include.verb, &include.noun);
            let mut through = Vec::new();
            let target = follow_include(&include, &[], 0, &mut through);
            seeds.insert(local.clone());
            self.loaded.includes.push(Included {
                local,
                target,
                group: include.prefix.clone(),
                include,
                through,
            });
        }
        let loaded = started.elapsed();
        seeds.extend(added);
        let dirty = dependents(&self.loaded, seeds);
        let mut previous = std::mem::take(&mut self.services);
        previous.retain(|name, _| !dirty.contains(name));
        let (services, failures) = resolve(&self.loaded, previous);
        self.services = services;
        self.failures = failures;
        Ok(MergeTimes {
            load: loaded,
            resolve: started.elapsed().saturating_sub(loaded),
            files: read.len(),
            resolved: dirty,
        })
    }

    /// A service that implements one of a file not read yet failed to register: read that file, as Java looks the
    /// implemented service up by name, and repeat for what that file implements. A file that cannot be read is logged.
    fn merge_implemented(&mut self) {
        loop {
            let missing: Vec<PathBuf> = self
                .loaded
                .defined
                .values()
                .flat_map(|def| def.implements.iter().map(|implement| implement.service.clone()))
                .filter(|target| !self.services.contains_key(target))
                .filter_map(|target| service_file_of(&target))
                .filter(|file| !self.searched.contains(file) && !self.loaded.files.contains(&normalize(file)))
                .collect();
            let Some(file) = missing.into_iter().next() else {
                break;
            };
            self.searched.insert(file.clone());
            if let Err(err) = self.merge(std::slice::from_ref(&file)) {
                tracing::warn!(error = %err, path = %file.display(), "could not read the service file for an implemented service");
            }
        }
    }
}

/// `seeds` and every name that implements or includes one of them, transitively: what resolves again when they change.
/// The reverse edges are made from the definitions in one pass, with no file read.
fn dependents(loaded: &Loaded, seeds: BTreeSet<String>) -> BTreeSet<String> {
    let mut edges: HashMap<&str, Vec<&str>> = HashMap::new();
    for (name, def) in &loaded.defined {
        for implement in &def.implements {
            edges.entry(implement.service.as_str()).or_default().push(name.as_str());
        }
    }
    for included in &loaded.includes {
        if let Ok(target) = &included.target {
            edges.entry(target.as_str()).or_default().push(included.local.as_str());
        }
    }
    let mut pending: Vec<String> = seeds.iter().cloned().collect();
    let mut dirty = seeds;
    while let Some(name) = pending.pop() {
        for dependent in edges.get(name.as_str()).into_iter().flatten() {
            if dirty.insert((*dependent).to_string()) {
                pending.push((*dependent).to_string());
            }
        }
    }
    dirty
}

/// The services of `loaded` with includes and implements resolved, and the failures. The services in `previous` are
/// resolved already and stay as they are.
fn resolve(
    loaded: &Loaded,
    previous: BTreeMap<String, Arc<ServiceDef>>,
) -> (BTreeMap<String, Arc<ServiceDef>>, Vec<String>) {
    let mut failures: Vec<String> = loaded.failures.iter().map(|(_, failure)| failure.clone()).collect();
    let done: BTreeSet<String> = previous.keys().cloned().collect();
    let mut services = previous;
    for (name, def) in &loaded.defined {
        if !done.contains(name) {
            services.insert(name.clone(), Arc::clone(def));
        }
    }
    // Includes first, so a service can implement a name that is only an include alias.
    resolve_includes(loaded, &mut services, &mut failures);
    resolve_implements(&mut services, &mut failures, done);
    (services, failures)
}

#[cfg(test)]
thread_local! {
    /// The service files this thread parsed, for the tests that count them.
    static PARSED: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Read one service file. A file in a `service` directory of `roots` also queues the files of the same path in the
/// other directories, and a service it defines replaces one of the same name only from a later directory, so a
/// component overrides the framework and the components before it, as Java's `findServiceNode`.
fn load_file(
    path: &Path,
    roots: &[PathBuf],
    loaded: &mut Loaded,
    includes: &mut Vec<ServiceInclude>,
    pending: &mut Vec<PathBuf>,
    added: &mut Vec<String>,
    parsed: &mut HashMap<PathBuf, MNode>,
) -> Result<(), Error> {
    let path = normalize(path);
    if !loaded.files.insert(path.clone()) {
        return Ok(());
    }
    let prefix = service_prefix(&path);
    let group = loaded.groups.entry(prefix.clone()).or_default();
    group.files.insert(path.clone());
    // A file that does not parse loses only its own services, as in Java, where a file is read when one of its
    // services is first looked up. A file the caller parsed already is not read again.
    let read = parsed.remove(&path).map_or_else(
        || {
            #[cfg(test)]
            PARSED.with(|parsed| parsed.borrow_mut().push(path.clone()));
            MNode::parse_file(&path)
        },
        Ok,
    );
    let root = match read {
        Ok(root) => root,
        Err(err) => {
            tracing::error!(error = %err, "Could not read service file {}, its services are not registered", path.display());
            loaded
                .failures
                .push((path.clone(), format!("{} could not be read: {err}", path.display())));
            return Ok(());
        }
    };
    let mut failures = Vec::new();
    if !root.has_name("services") {
        failures.push(format!("{} root is {} and not services", path.display(), root.name()));
        loaded
            .failures
            .extend(failures.into_iter().map(|failure| (path.clone(), failure)));
        return Ok(());
    }
    let place = roots.iter().enumerate().find_map(|(rank, root)| {
        path.strip_prefix(root)
            .ok()
            .map(|relative| (rank, relative.to_path_buf()))
    });
    if let Some((_, relative)) = &place {
        for root in roots {
            let other = root.join(relative);
            if other != path && moqui_lib::vfs::is_file(&other) {
                pending.push(other);
            }
        }
    }
    let rank = place.map(|(rank, _)| rank);
    let mut names = Vec::new();
    for child in root.child_iter() {
        match &*child.name_rc() {
            "service" => {
                if let Some(def) = load_service(&prefix, &child, &mut failures) {
                    names.push(def.name.clone());
                    if let (Some(rank), Some(&have)) = (rank, loaded.ranks.get(&def.name)) {
                        if have > rank {
                            continue;
                        }
                        tracing::info!(
                            "Found service {} at {} which overrides an earlier one",
                            def.name,
                            path.display()
                        );
                    }
                    if let Some(rank) = rank {
                        loaded.ranks.insert(def.name.clone(), rank);
                    }
                    added.push(def.name.clone());
                    loaded.defined.insert(def.name.clone(), Arc::new(def));
                }
            }
            "service-include" => {
                let verb = child.attribute("verb").unwrap_or_default();
                let noun = child.attribute("noun").unwrap_or_default();
                let location = child.attribute("location").unwrap_or_default();
                names.push(service_name(&prefix, &verb, &noun));
                if location.is_empty() {
                    failures.push(format!(
                        "service-include {}.{} is missing a location",
                        prefix,
                        service_tail(&verb, &noun)
                    ));
                    continue;
                }
                let included = match resolve_location(&location) {
                    Ok(included) => included,
                    Err(err) => {
                        failures.push(format!(
                            "service-include {}.{} location {location} could not be resolved: {err}",
                            prefix,
                            service_tail(&verb, &noun)
                        ));
                        continue;
                    }
                };
                pending.push(included);
                includes.push(ServiceInclude {
                    prefix: prefix.clone(),
                    verb,
                    noun,
                    location,
                });
            }
            _ => {}
        }
    }
    loaded
        .failures
        .extend(failures.into_iter().map(|failure| (path.clone(), failure)));
    if let Some(group) = loaded.groups.get_mut(&prefix) {
        group.names.extend(names);
    }
    Ok(())
}

/// Whether the entered context's factory was booted for its artifacts only.
fn only_reads_artifacts() -> bool {
    ExecutionContext::with_current(|ec| ec.factory().resource().artifacts_only()).unwrap_or(false)
}

fn load_service(prefix: &str, node: &MNode, failures: &mut Vec<String>) -> Option<ServiceDef> {
    let Some(verb) = node.attribute("verb") else {
        failures.push(format!("service in {prefix} is missing verb"));
        return None;
    };
    let noun = node.attribute("noun").unwrap_or_default();
    let name = service_name(prefix, &verb, &noun);
    let type_name = node.attribute("type").unwrap_or_else(|| "inline".to_string());
    if type_name == "remote-json-rpc" {
        failures.push(format!("service {name} JSON-RPC is not included"));
        return None;
    }
    if type_name == "java" {
        failures.push(format!("service {name} has no Java runner"));
        return None;
    }
    if type_name == "camel" {
        failures.push(format!("service {name} type camel is not included"));
        return None;
    }
    let native_fn = ExecutionContext::with_current(|ec| {
        if type_name == "rust" {
            ec.factory()
                .native()
                .service_at(&node.attribute("location").unwrap_or_default())
        } else {
            ec.factory().native().runner_for(&type_name)
        }
    })
    .flatten();
    if native_fn.is_none()
        && !matches!(
            type_name.as_str(),
            "inline" | "entity-auto" | "script" | "interface" | "remote-rest" | "rust"
        )
    {
        failures.push(format!("service {name} has unknown type {type_name}"));
        return None;
    }
    if (type_name == "rust" || native_fn.is_some()) && node.first_named("actions").is_some() {
        failures.push(format!(
            "service {name} type {type_name} has actions; the registered function is the body"
        ));
        return None;
    }
    let mut expression_errors = Vec::new();
    if !expressions_ok(&name, node, &mut expression_errors) {
        failures.extend(expression_errors);
        return None;
    }
    // The generated script is what runs, so it is what must parse. This reaches every attribute
    // that becomes JavaScript, not only the ones named in `is_expression_attr`.
    if let Some(actions) = node.first_named("actions") {
        if let Err(err) = crate::script::check_actions(&actions.write_string()) {
            failures.push(format!("service {name} {err}"));
            return None;
        }
    }
    // As Java's `Integer.valueOf` and `Long.parseLong` of these attributes, text that is not a number fails the service.
    let numbers = (|| {
        Ok::<_, String>((
            timeout_of(node)?,
            seconds_attr(node, "semaphore-timeout", 120)?,
            seconds_attr(node, "semaphore-sleep", 5)?,
            seconds_attr(node, "semaphore-ignore", 3600)?,
        ))
    })();
    let (timeout, semaphore_timeout, semaphore_sleep, semaphore_ignore) = match numbers {
        Ok(numbers) => numbers,
        Err(err) => {
            failures.push(format!("service {name} {err}"));
            return None;
        }
    };
    let location = node.attribute("location").unwrap_or_default();
    let rust_fn = if type_name == "rust" && native_fn.is_none() {
        if location.is_empty() {
            failures.push(format!("service {name} type rust is missing a location"));
            return None;
        }
        match super::rust_services::get(&location) {
            Some(run) => Some(run),
            // Loads; a call says the feature is not built in (call.rs).
            None if super::rust_services::missing_feature(&location).is_some() => None,
            // A boot that only reads a project starts no tool factory, which may bind the function, and the project's own
            // crates need not be linked. The definition is read as any other; a call finds no function.
            None if !location.starts_with("moqui_") && only_reads_artifacts() => None,
            None => {
                failures.push(format!("service {name} rust location {location} is not registered"));
                return None;
            }
        }
    } else {
        None
    };
    let kind = if native_fn.is_some() {
        ServiceKind::Native
    } else if rust_fn.is_some() || type_name == "rust" {
        ServiceKind::Rust
    } else {
        kind_of(&type_name, &location)
    };
    let workflow = if let Some(policy) = node.attribute("workflow") {
        let job = node.attribute("workflow-job").unwrap_or_default();
        let version = node.attribute("workflow-version").unwrap_or_default();
        if policy != "local"
            || !job.starts_with("WF_")
            || job.len() <= 3
            || job.len() > 63
            || !job.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || version.trim().is_empty()
            || version.len() > 64
            || node.attribute("outside-effect").is_some()
            || !matches!(
                transaction_of(node),
                TransactionAttribute::UseOrBegin | TransactionAttribute::Cache
            )
        {
            failures.push(format!(
                "service {name} needs a local workflow, registered job, version and shared transaction"
            ));
            return None;
        }
        Some(LocalWorkflow { job, version })
    } else if node.attribute("workflow-job").is_some() || node.attribute("workflow-version").is_some() {
        failures.push(format!(
            "service {name} has workflow metadata without a workflow policy"
        ));
        return None;
    } else {
        None
    };
    let def = ServiceDef {
        workflow,
        name: name.clone(),
        verb,
        noun,
        kind,
        service_type: type_name,
        no_remember_parameters: bool_attr(node, "no-remember-parameters", false),
        internal: bool_attr(node, "internal", false),
        location,
        rust_fn,
        native_fn,
        method: node.attribute("method").unwrap_or_default(),
        actions: node
            .first_named("actions")
            .map(|node| node.write_string())
            .unwrap_or_default(),
        action_source: node
            .first_named("actions")
            .map(|actions| moqui_lib::error::SourceLocation {
                file: actions.file_location(),
                line: actions.line(),
                column: actions.column(),
            }),
        actions_prepared: crate::script::PreparedActions::default(),
        authenticate: authenticate_of(node),
        authz_action: node.attribute("authz-action"),
        validate_input: bool_attr(node, "validate", true),
        transaction: transaction_of(node),
        transaction_declared: node.attribute("transaction").is_some_and(|value| !value.is_empty()),
        no_tx_cache: bool_attr(node, "no-tx-cache", false),
        read_only: bool_attr(node, "read-only", false),
        outside_effect: outside_effect_of(node),
        timeout,
        semaphore: semaphore_of(node),
        semaphore_name: node.attribute("semaphore-name"),
        semaphore_timeout,
        semaphore_sleep,
        semaphore_ignore,
        semaphore_parameter: node.attribute("semaphore-parameter"),
        operation: node.attribute("operation").filter(|name| !name.is_empty()),
        operation_ref: node.attribute("operation-ref").filter(|name| !name.is_empty()),
        in_params: node
            .first_named("in-parameters")
            .map(|node| parse_param_list(&node))
            .unwrap_or_default(),
        out_params: node
            .first_named("out-parameters")
            .map(|node| parse_param_list(&node))
            .unwrap_or_default(),
        implements: node
            .children_named("implements")
            .iter()
            .filter_map(|child| {
                let service = child.attribute("service")?;
                let required = match child.attribute("required").as_deref() {
                    Some(value) if value.eq_ignore_ascii_case("true") => Some(true),
                    Some(value) if value.eq_ignore_ascii_case("false") => Some(false),
                    _ => None,
                };
                Some(ImplementRef { service, required })
            })
            .collect(),
        expanded_in: super::validate::ExpandedParams::default(),
        expanded_out: super::validate::ExpandedParams::default(),
    };
    Some(def)
}

fn kind_of(type_name: &str, location: &str) -> ServiceKind {
    match type_name {
        "entity-auto" => ServiceKind::EntityAuto,
        "script" if is_groovy_location(location) => ServiceKind::Unsupported,
        "script" => ServiceKind::Script,
        "interface" => ServiceKind::Interface,
        "remote-rest" => ServiceKind::RemoteRest,
        _ => ServiceKind::Inline,
    }
}

/// A Groovy script, as a component written for Java Moqui names it, is not runnable here.
fn is_groovy_location(location: &str) -> bool {
    let path = location.split(['?', '#']).next().unwrap_or(location);
    path.to_ascii_lowercase().ends_with(".groovy")
}

/// The `outside-effect` of a service. A value that is none of them is logged and taken as a program of the host, so a
/// misspelled one refuses rather than lets through.
fn outside_effect_of(node: &MNode) -> Option<crate::entity::fence::Effect> {
    let value = node.attribute("outside-effect").filter(|value| !value.is_empty())?;
    Some(crate::entity::fence::Effect::parse(&value).unwrap_or_else(|| {
        tracing::error!(
            "outside-effect={value:?} of a service is not resource, process, sql, remote-call, mail or print"
        );
        crate::entity::fence::Effect::Process
    }))
}

fn authenticate_of(node: &MNode) -> Authenticate {
    node.with_attribute("authenticate", |value| match value {
        Some("false") => Authenticate::Off,
        Some("anonymous-all") => Authenticate::AnonymousAll,
        Some("anonymous-view") => Authenticate::AnonymousView,
        _ => Authenticate::Required,
    })
}

fn transaction_of(node: &MNode) -> TransactionAttribute {
    node.with_attribute("transaction", |value| match value {
        Some("ignore") => TransactionAttribute::Ignore,
        Some("force-new") => TransactionAttribute::ForceNew,
        Some("cache") => TransactionAttribute::Cache,
        Some("force-cache") => TransactionAttribute::ForceCache,
        _ => TransactionAttribute::UseOrBegin,
    })
}

/// `transaction-timeout` in seconds; none when absent or not above zero. Text that is not a whole number is an error.
fn timeout_of(node: &MNode) -> Result<Option<Duration>, String> {
    let Some(text) = node.attribute("transaction-timeout").filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    let seconds = text
        .parse::<i32>()
        .map_err(|_| format!("transaction-timeout {text} is not a whole number"))?;
    Ok(u64::try_from(seconds)
        .ok()
        .filter(|seconds| *seconds > 0)
        .map(Duration::from_secs))
}

fn semaphore_of(node: &MNode) -> SemaphoreMode {
    node.with_attribute("semaphore", |value| match value {
        Some("fail") => SemaphoreMode::Fail,
        Some("wait") => SemaphoreMode::Wait,
        _ => SemaphoreMode::None,
    })
}

/// A seconds attribute, `default` when absent or empty. Text that is not a whole number is an error.
fn seconds_attr(node: &MNode, name: &str, default: u64) -> Result<Duration, String> {
    let Some(text) = node.attribute(name).filter(|text| !text.is_empty()) else {
        return Ok(Duration::from_secs(default));
    };
    let seconds = text
        .parse::<i64>()
        .map_err(|_| format!("{name} {text} is not a whole number"))?;
    Ok(Duration::from_secs(u64::try_from(seconds).unwrap_or(0)))
}

fn bool_attr(node: &MNode, name: &str, default: bool) -> bool {
    node.with_attribute(name, |value| match value {
        Some(value) if value.eq_ignore_ascii_case("true") => true,
        Some(value) if value.eq_ignore_ascii_case("false") => false,
        _ => default,
    })
}

fn expressions_ok(service: &str, node: &MNode, errors: &mut Vec<String>) -> bool {
    let mut ok = true;
    if node.has_name("script") {
        if let Some(text) = node.text() {
            if let Err(err) = check_javascript(service, &text) {
                errors.push(err);
                ok = false;
            }
        }
    }
    node.for_each_attribute(|key, value| {
        if is_expression_attr(key) {
            if let Err(err) = check_javascript(service, value) {
                errors.push(err);
                ok = false;
            }
        }
    });
    node.for_each_child(|child| {
        if !expressions_ok(service, child, errors) {
            ok = false;
        }
    });
    ok
}

fn is_expression_attr(key: &str) -> bool {
    matches!(key, "from" | "condition" | "default" | "in-map")
}

fn check_javascript(service: &str, text: &str) -> Result<(), String> {
    crate::script::parse_js(text).map_err(|err| format!("service {service} {err}"))
}

/// A definition with the `in-parameters` of `list` alone, for a screen's agent tool: its schema and the check of its
/// input are then those of a service ([`super::call::ToolService`]). It is not registered and never called.
pub(crate) fn tool_definition(name: &str, list: &MNode) -> Result<ServiceDef, String> {
    let mut errors = Vec::new();
    if !expressions_ok(name, list, &mut errors) {
        return Err(errors.join("; "));
    }
    Ok(ServiceDef {
        kind: ServiceKind::Inline,
        service_type: "inline".to_string(),
        validate_input: true,
        in_params: parse_param_list(list),
        ..ServiceDef::implicit(name, "", "")
    })
}

fn parse_param_list(node: &MNode) -> Vec<ParamDef> {
    let mut params = Vec::new();
    for child in node.child_iter() {
        match &*child.name_rc() {
            "parameter" => params.push(parse_parameter(&child)),
            "auto-parameters" => params.push(parse_auto(&child)),
            _ => {}
        }
    }
    params
}

fn parse_parameter(node: &MNode) -> ParamDef {
    ParamDef {
        name: node.attribute("name").unwrap_or_default(),
        java_type: node
            .attribute("type")
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "String".to_string()),
        required: required_of(node, Required::False),
        // As Java's `ParameterInfo`, an empty `default-value` is no default.
        default_value: node.attribute("default-value").filter(|text| !text.is_empty()),
        default_expr: node.attribute("default").filter(|text| !text.is_empty()),
        allow_html: allow_html_of(node),
        checks: parse_checks(node),
        auto: None,
        entity_name: node.attribute("entity-name").filter(|text| !text.is_empty()),
        field_name: node.attribute("field-name").filter(|text| !text.is_empty()),
        format: node.attribute("format").filter(|text| !text.is_empty()),
        description: node
            .first_named("description")
            .and_then(|child| child.text())
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty()),
        // nested parameters and auto-parameters (a Map's entries from an entity's fields), expanded at the call
        children: parse_param_list(node),
        given: MERGED_ATTRIBUTES
            .into_iter()
            .filter(|name| node.has_attribute(name))
            .collect(),
    }
}

fn parse_auto(node: &MNode) -> ParamDef {
    let include = node.with_attribute("include", |value| match value {
        Some("pk") => Include::Pk,
        Some("nonpk") => Include::NonPk,
        _ => Include::All,
    });
    let exclude = node
        .children_named("exclude")
        .iter()
        .filter_map(|child| child.attribute("field-name"))
        .collect();
    let required = required_of(node, Required::False);
    ParamDef {
        name: String::new(),
        java_type: "String".to_string(),
        required,
        default_value: None,
        default_expr: None,
        allow_html: AllowHtml::None,
        checks: Vec::new(),
        auto: Some(AutoParams {
            allow_html: allow_html_of(node),
            entity_name: node.attribute("entity-name"),
            include,
            exclude,
            required,
        }),
        entity_name: None,
        field_name: None,
        format: None,
        description: None,
        children: Vec::new(),
        given: BTreeSet::new(),
    }
}

fn required_of(node: &MNode, default: Required) -> Required {
    node.with_attribute("required", |value| match value {
        Some("true") => Required::True,
        Some("false") => Required::False,
        Some("disabled") => Required::Disabled,
        _ => default,
    })
}

fn parse_checks(node: &MNode) -> Vec<Check> {
    let mut checks = Vec::new();
    for child in node.child_iter() {
        if let Some(check) = parse_check(&child) {
            checks.push(check);
        }
    }
    checks
}

fn parse_check(node: &MNode) -> Option<Check> {
    let check = match &*node.name_rc() {
        "matches" => Check::Matches {
            regexp: node.attribute("regexp").unwrap_or_default(),
            message: node.attribute("message").unwrap_or_default(),
        },
        "number-range" => Check::NumberRange {
            min: node.attribute("min"),
            min_eq: bool_attr(node, "min-include-equals", true),
            max: node.attribute("max"),
            max_eq: bool_attr(node, "max-include-equals", false),
            message: node.attribute("message"),
        },
        "number-integer" => Check::NumberInteger,
        "number-decimal" => Check::NumberDecimal,
        "text-length" => Check::TextLength {
            min: usize_attr(node, "min"),
            max: usize_attr(node, "max"),
        },
        "text-email" => Check::TextEmail,
        "text-url" => Check::TextUrl,
        "text-letters" => Check::TextLetters,
        "text-digits" => Check::TextDigits,
        "time-range" => Check::TimeRange {
            after: node.attribute("after"),
            before: node.attribute("before"),
            format: node.attribute("format"),
        },
        "credit-card" => Check::CreditCard {
            types: node.attribute("types"),
        },
        "val-or" => Check::Or(parse_checks(node)),
        "val-and" => Check::And(parse_checks(node)),
        "val-not" => Check::Not(parse_checks(node)),
        _ => return None,
    };
    Some(check)
}

fn usize_attr(node: &MNode, name: &str) -> Option<usize> {
    node.with_attribute(name, |text| text.and_then(|text| text.parse().ok()))
}

/// Resolve the implements of each service not in `done`, the names resolved already.
fn resolve_implements(
    services: &mut BTreeMap<String, Arc<ServiceDef>>,
    failures: &mut Vec<String>,
    mut done: BTreeSet<String>,
) {
    let names: Vec<String> = services.keys().filter(|name| !done.contains(*name)).cloned().collect();
    for name in names {
        let mut stack = Vec::new();
        resolve_one(&name, services, failures, &mut done, &mut stack);
    }
}

fn resolve_one(
    name: &str,
    services: &mut BTreeMap<String, Arc<ServiceDef>>,
    failures: &mut Vec<String>,
    done: &mut BTreeSet<String>,
    stack: &mut Vec<String>,
) {
    if done.contains(name) || !services.contains_key(name) {
        return;
    }
    if stack.iter().any(|item| item == name) {
        failures.push(format!("service {name} implements itself"));
        services.remove(name);
        return;
    }
    stack.push(name.to_string());
    let implements = services.get(name).map(|def| def.implements.clone()).unwrap_or_default();
    let mut targets = Vec::new();
    for implement in implements {
        if !services.contains_key(&implement.service) {
            failures.push(format!(
                "service {name} implements unknown service {}",
                implement.service
            ));
            services.remove(name);
            stack.pop();
            return;
        }
        resolve_one(&implement.service, services, failures, done, stack);
        if !services.contains_key(name) || !services.contains_key(&implement.service) {
            if services.contains_key(name) {
                failures.push(format!(
                    "service {name} implements unknown service {}",
                    implement.service
                ));
                services.remove(name);
            }
            stack.pop();
            return;
        }
        let Some(target) = services.get(&implement.service).map(Arc::clone) else {
            stack.pop();
            return;
        };
        targets.push((target, implement.required));
    }
    if !targets.is_empty() {
        if let Some(def) = services.get_mut(name) {
            let def = Arc::make_mut(def);
            // As Java: the implemented services' parameters first, then the service's own merged into them by name.
            let (mut in_params, mut out_params) = (Vec::new(), Vec::new());
            for (target, required) in &targets {
                def.no_remember_parameters |= target.no_remember_parameters;
                implemented(&mut in_params, &target.in_params, *required, &target.noun);
                implemented(&mut out_params, &target.out_params, *required, &target.noun);
            }
            merge_own(&mut in_params, std::mem::take(&mut def.in_params));
            merge_own(&mut out_params, std::mem::take(&mut def.out_params));
            def.in_params = in_params;
            def.out_params = out_params;
        }
    }
    done.insert(name.to_string());
    stack.pop();
}

/// A service's own parameters `own` merged by name into the implemented ones in `dest`, in the order written, as Java's
/// `ServiceDefinition` merges them: up to its first `auto-parameters`, each merges now; from there on each is added
/// after it as written, so that the expansion at the call (`validate::expand_params`) merges the auto fields first and a
/// parameter written after them last, its attributes winning over a field's of its name. When the implemented ones hold
/// an `auto-parameters` themselves (an implemented service's own, not yet expanded), every own parameter is added after
/// them: Java merges the service's parameters onto the implemented service's merged ones, auto fields and all.
fn merge_own(dest: &mut Vec<ParamDef>, own: Vec<ParamDef>) {
    let mut after_auto = dest.iter().any(|param| param.name.is_empty() && param.auto.is_some());
    for param in own {
        after_auto |= param.name.is_empty() && param.auto.is_some();
        if after_auto {
            dest.push(param);
        } else {
            merge_param(dest, param);
        }
    }
}

/// The parameters of an implemented service, added before the service's own, with `required` set on each when the
/// `implements` element has it. A `required="disabled"` parameter is left out: it behaves as if it did not exist. When
/// two implemented services have a parameter of the same name the first one's is kept; one service's own list keeps a
/// name twice in its order (a parameter after an `auto-parameters`, [`merge_own`]) for the expansion to merge, as Java
/// copies the implemented service's merged parameters. An `auto-parameters` with no `entity-name` reads the implemented
/// service's noun, as Java expands it on that service before copying.
fn implemented(dest: &mut Vec<ParamDef>, extra: &[ParamDef], required: Option<bool>, noun: &str) {
    let earlier: std::collections::HashSet<String> = dest
        .iter()
        .filter(|have| !have.name.is_empty())
        .map(|have| have.name.clone())
        .collect();
    for param in extra {
        if param.required == Required::Disabled {
            continue;
        }
        if !param.name.is_empty() && earlier.contains(&param.name) {
            continue;
        }
        let mut param = param.clone();
        if let Some(auto) = param.auto.as_mut() {
            if auto.entity_name.as_deref().is_none_or(str::is_empty) && !noun.is_empty() {
                auto.entity_name = Some(noun.to_string());
            }
        }
        if let Some(flag) = required {
            let flag = if flag { Required::True } else { Required::False };
            param.required = flag;
            param.given.insert("required");
            if let Some(auto) = param.auto.as_mut() {
                auto.required = flag;
            }
        }
        dest.push(param);
    }
}

/// Add a service under each include's local name, a copy of the service it names as that file defines it.
fn resolve_includes(loaded: &Loaded, services: &mut BTreeMap<String, Arc<ServiceDef>>, failures: &mut Vec<String>) {
    let mut aliases = Vec::new();
    for Included { local, target, .. } in &loaded.includes {
        match target {
            Ok(target) if loaded.defined.contains_key(target) => aliases.push((local, target)),
            Ok(target) => failures.push(format!("service {local} include did not resolve to {target}")),
            Err(err) => failures.push(err.clone()),
        }
    }
    for (local, target) in aliases {
        if services.contains_key(local) {
            continue;
        }
        let Some(def) = loaded.defined.get(target) else {
            continue;
        };
        let mut alias = ServiceDef::clone(def);
        alias.name.clone_from(local);
        services.insert(local.clone(), Arc::new(alias));
    }
}

/// The service `include` names, following an include of an include; `through` gets each file it reads.
fn follow_include(
    include: &ServiceInclude,
    stack: &[PathBuf],
    depth: usize,
    through: &mut Vec<PathBuf>,
) -> Result<String, String> {
    if depth > 32 {
        return Err(format!(
            "service-include {} is too deep",
            service_name(&include.prefix, &include.verb, &include.noun)
        ));
    }
    let path = resolve_location(&include.location).map_err(|err| err.to_string())?;
    let path = normalize(&path);
    through.push(path.clone());
    if stack.iter().any(|seen| seen == &path) {
        return Err(format!(
            "service-include {} is circular",
            service_name(&include.prefix, &include.verb, &include.noun)
        ));
    }
    let root = MNode::parse_file(&path).map_err(|err| err.to_string())?;
    let Some(node) = find_member(&root, &include.verb, &include.noun) else {
        return Err(format!(
            "service-include {} was not found in {}",
            service_name(&include.prefix, &include.verb, &include.noun),
            path.display()
        ));
    };
    if node.has_name("service-include") {
        let location = node.attribute("location").unwrap_or_default();
        let next = ServiceInclude {
            prefix: service_prefix(&path),
            verb: include.verb.clone(),
            noun: include.noun.clone(),
            location,
        };
        let mut stack = stack.to_vec();
        stack.push(path);
        return follow_include(&next, &stack, depth + 1, through);
    }
    let verb = node.attribute("verb").unwrap_or_else(|| include.verb.clone());
    let noun = node.attribute("noun").unwrap_or_default();
    Ok(service_name(&service_prefix(&path), &verb, &noun))
}

fn find_member(root: &MNode, verb: &str, noun: &str) -> Option<MNode> {
    root.children().into_iter().find(|child| {
        let name = child.name();
        if name != "service" && name != "service-include" {
            return false;
        }
        let child_verb = child.attribute("verb").unwrap_or_default();
        let child_noun = child.attribute("noun").unwrap_or_default();
        if noun.is_empty() {
            format!("{child_verb}{child_noun}") == verb || (child_verb == verb && child_noun.is_empty())
        } else {
            child_verb == verb && child_noun == noun
        }
    })
}

/// The prefix a service file gives its services: its path under `service/`, the `.xml` dropped and `/` as `.`
/// (`service/moqui/example/ExampleServices.xml` is `moqui.example.ExampleServices`), empty outside one.
pub fn service_prefix(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let Some((_, rest)) = text.rsplit_once("/service/") else {
        return String::new();
    };
    let rest = rest.strip_suffix(".xml").unwrap_or(rest);
    if rest.is_empty() {
        String::new()
    } else {
        rest.replace('/', ".")
    }
}

fn service_tail(verb: &str, noun: &str) -> String {
    if noun.is_empty() {
        verb.to_string()
    } else {
        format!("{verb}#{noun}")
    }
}

fn service_name(prefix: &str, verb: &str, noun: &str) -> String {
    let tail = service_tail(verb, noun);
    if prefix.is_empty() {
        tail
    } else {
        format!("{prefix}.{tail}")
    }
}

fn normalize(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// The `service-file` locations in the framework conf, resolved. [`lint`] with no paths registers
/// these; a host that registers more passes these first.
///
/// # Errors
///
/// Returns an error when the conf cannot be read. A location that cannot be resolved is logged and skipped.
pub fn configured_service_files() -> Result<Vec<PathBuf>, Error> {
    configured_paths()
}

pub(crate) fn configured_paths() -> Result<Vec<PathBuf>, Error> {
    let configured = ExecutionContext::with_current(|ec| ec.factory().conf_text().to_string())
        .filter(|conf| !conf.trim().is_empty())
        .map(|conf| MNode::parse_shared("moqui-conf", &conf))
        .transpose()?;
    let root = match configured.filter(|root| root.first_named("service-facade").is_some()) {
        Some(root) => root,
        None => MNode::parse_file(framework_dir().join("conf/MoquiDefaultConf.xml"))?,
    };
    let facade = root
        .first_named("service-facade")
        .ok_or_else(|| Error::new("service-facade is missing"))?;
    let mut paths = Vec::new();
    for node in facade.named_iter("service-file") {
        let Some(location) = node.attribute("location") else {
            continue;
        };
        if location.is_empty() {
            continue;
        }
        match resolve_location(&location) {
            Ok(path) => paths.push(path),
            Err(err) => {
                tracing::error!(error = %err, "Could not resolve service-file location {location}, skipping it")
            }
        }
    }
    Ok(paths)
}

/// `classpath://` and `component://` locations. Copied from the private entity loader.
fn resolve_location(location: &str) -> Result<PathBuf, Error> {
    crate::context::locate(location).map_err(|err| Error::new(err.message().to_string()))
}

fn framework_dir() -> PathBuf {
    crate::context::framework_dir()
}

#[cfg(test)]
#[path = "define_tests.rs"]
mod tests;
