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

//! The host a preview's proposed screen text runs on (plans/archive/Security-Review-Low.md SEC-AI-102): an allow-list.
//!
//! While a proposed screen's code runs ([`crate::screen::proposed_running`]), each run of its text (an action block, a
//! widget or condition expression, a `${}` template) is a [`PreviewCode`] region. Inside it a script calls only the host
//! members [`allowed`] names: entity finds and values and service calls, with authorization applying; `ec.message`,
//! `ec.l10n` and `ec.logger`; the context; the user's reads; the pure helper objects; `sri`'s reads and URLs; and
//! `ec.resource`'s `expand`, `expression` and `condition`, which run more of the same text in the same region. Every
//! other member throws "not available in a preview": every `ec.web` member, the rest of `ec.resource`, `ec.cache`,
//! `ec.factory`, `ec.artifactExecution` but `authzLocked`, raw SQL and the other `tools`, the user's switches and the
//! effective time, `ec.screen` and `sri`'s renders and writes.
//!
//! The restriction holds while the region's code is what runs: the top artifact frame is a screen's. Work the text
//! calls into pushes a frame of its own (an entity find's, a service call's), and the trusted code that work runs (an
//! entity filter, a service's body, an ECA rule) has the whole host again; a service call also lifts the region
//! ([`lift`]). The framework's own render code (the templates), which runs around the regions, is not restricted.

use std::cell::Cell;

/// What the entries pass over on this thread ([`skipped`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Skips {
    Nothing,
    /// A proposed screen's, in a preview with no runtime of its own ([`PreviewHeld`]).
    Proposed,
    /// Every screen's ([`ScreensRead`]).
    All,
}

thread_local! {
    /// How many [`PreviewCode`] regions are open on this thread, zero inside a [`lift`].
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

thread_local! {
    /// What is passed over while a preview holds the thread with no runtime of its own ([`PreviewHeld`]), whose text
    /// runs no code, or a report only reads the screens ([`ScreensRead`]).
    static SKIPS: Cell<Skips> = const { Cell::new(Skips::Nothing) };
    /// Set while a preview holds the thread with a runtime of its own ([`PreviewHeld`]): the screens' code outside a
    /// region (the framework's render units, the shell's actions) runs on the units' list ([`unit_allowed`]).
    static HELD: Cell<bool> = const { Cell::new(false) };
}

/// A preview's hold of the thread's script runtime ([`crate::screen::overlay::with`]): a fresh one with its built-in
/// objects frozen, or, when a script runs on the thread now, no code of the proposed text at all: the preview renders
/// its structure and literal text with its code left out ([`skipped`]).
pub(crate) struct PreviewHeld {
    _runtime: Option<crate::script::oxide::PreviewRuntime>,
    skips_before: Skips,
    held_before: bool,
}

impl PreviewHeld {
    pub(crate) fn hold() -> Self {
        let runtime = crate::script::oxide::PreviewRuntime::enter();
        let shared = runtime.is_none();
        if shared {
            tracing::warn!("a preview of proposed screen text renders inside a script: its code is left out");
        }
        let skips = match SKIPS.with(Cell::get) {
            Skips::All => Skips::All,
            _ if shared => Skips::Proposed,
            _ => Skips::Nothing,
        };
        Self {
            _runtime: runtime,
            skips_before: SKIPS.with(|held| held.replace(skips)),
            held_before: HELD.with(|held| held.replace(!shared)),
        }
    }
}

impl Drop for PreviewHeld {
    fn drop(&mut self) {
        SKIPS.with(|held| held.set(self.skips_before));
        HELD.with(|held| held.set(self.held_before));
    }
}

/// No screen's code runs on this thread while it lives, but the framework's render units: a report that only reads the
/// screens of a project, which `moqui lint --screens --qvt-static` makes of files that anybody may have written. What
/// would run is passed over ([`skipped`]).
pub(crate) struct ScreensRead(Skips);

impl ScreensRead {
    pub(crate) fn hold() -> Self {
        Self(SKIPS.with(|held| held.replace(Skips::All)))
    }

    /// Whether one lives on this thread.
    pub(crate) fn held() -> bool {
        SKIPS.with(Cell::get) == Skips::All
    }
}

impl Drop for ScreensRead {
    fn drop(&mut self) {
        SKIPS.with(|held| held.set(self.0));
    }
}

/// Whether a screen's code is passed over now instead of run: a preview holds the thread with no runtime of its own
/// ([`PreviewHeld`], a preview asked for inside a running script) and a proposed screen's code would run
/// ([`crate::screen::proposed_running`]), or the screens are only read ([`ScreensRead`]). The entries then run nothing
/// and give a placeholder: actions are skipped, a condition is false, a value or a field's value null, a map empty, and
/// a `${}` template its text with each expression as [`placeholder`] shows it. The preview shows the proposed screen's
/// labels, structure and literal text. What reaches [`enter`] anyway is refused there.
pub(crate) fn skipped() -> bool {
    match SKIPS.with(Cell::get) {
        Skips::Nothing => false,
        Skips::Proposed => crate::screen::proposed_running(),
        Skips::All => true,
    }
}

/// What a `${}` template of proposed text shows when its code is skipped ([`skipped`]): its literal text, each
/// `${...}` expression as `…`. No `${` is left, so trusted code that expands the text later runs none of it.
pub(crate) fn placeholder(template: &str) -> String {
    let bytes = template.as_bytes();
    let mut text = String::with_capacity(template.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'$' && bytes.get(index + 1) == Some(&b'{') {
            if let Some(end) = crate::script::template::scan_expression(template, index + 2, b'}') {
                text.push('…');
                index = end + 1;
                continue;
            }
        }
        let ch = template[index..].chars().next().unwrap_or('\u{FFFD}');
        text.push(ch);
        index += ch.len_utf8();
    }
    while text.contains("${") {
        text = text.replace("${", "{");
    }
    text
}

/// A run of a preview's proposed text, while it lives; nothing when no proposed screen's code runs.
#[must_use = "dropping the guard ends the region"]
pub(crate) struct PreviewCode {
    before: Option<u32>,
    _held: Option<moqui_lib::proposal::Held>,
}

/// Open a region when a proposed screen's code runs now ([`crate::screen::proposed_running`]).
///
/// # Errors
///
/// When the preview has no runtime of its own ([`PreviewHeld`]), or the screens are only read ([`ScreensRead`]): the
/// text runs no code then. The entries pass over the text before this ([`skipped`]), so this refuses only what would
/// run anyway.
pub(crate) fn enter() -> Result<PreviewCode, crate::context::Error> {
    if ScreensRead::held() {
        return Err(crate::context::Error::new(
            "the screens are only read here: none of their code runs",
        ));
    }
    if !crate::screen::proposed_running() {
        return Ok(PreviewCode::of(None));
    }
    if SKIPS.with(Cell::get) == Skips::Proposed {
        return Err(crate::context::Error::new(
            "a preview of proposed screen text inside a script runs none of its code",
        ));
    }
    Ok(PreviewCode::of(Some(
        DEPTH.with(|depth| depth.replace(depth.get() + 1)),
    )))
}

/// Open a region for an entry that evaluates text, an expression, a template's `${}`, a condition, a map or an actions
/// snippet of a definition (a drop-down's `entity-options`, a form-list's count find): as [`enter`] does, and also
/// whenever a preview holds this thread's runtime ([`PreviewHeld`]), whatever the artifact stack says. Trusted code that
/// expands a proposed definition's text (the shell's menu titles, under the webroot's frame) then runs it on the
/// region's list too; only the render units' own code, which evaluates no definition's text, keeps the units' list
/// (SEC-AI-102).
///
/// # Errors
///
/// As [`enter`].
pub(crate) fn enter_entry() -> Result<PreviewCode, crate::context::Error> {
    if HELD.with(Cell::get) && !crate::screen::proposed_running() {
        return Ok(PreviewCode::of(Some(
            DEPTH.with(|depth| depth.replace(depth.get() + 1)),
        )));
    }
    enter()
}

/// Lift the regions open on this thread while the guard lives: trusted code the text called (a service's own code, an
/// ECA rule's actions) has the whole host, but for what a service may not read for proposed code
/// ([`crate::context::proposed`]).
pub(crate) fn lift() -> PreviewCode {
    let before = DEPTH.with(|depth| depth.replace(0));
    PreviewCode {
        before: (before > 0).then_some(before),
        _held: (before > 0).then(|| crate::context::proposed::hold(true, Vec::new())),
    }
}

impl Drop for PreviewCode {
    fn drop(&mut self) {
        if let Some(before) = self.before {
            DEPTH.with(|depth| depth.set(before));
        }
    }
}

impl PreviewCode {
    fn of(before: Option<u32>) -> Self {
        Self { before, _held: None }
    }

    /// Whether this guard opened a region.
    pub(crate) fn opened(&self) -> bool {
        self.before.is_some() && DEPTH.with(Cell::get) > 0
    }
}

/// Whether the code running now is a preview's proposed text: a region is open and the top artifact frame is a
/// screen's (not an entity find's or a service call's that the text called into).
pub(crate) fn restricted() -> bool {
    DEPTH.with(Cell::get) > 0
        && crate::context::ExecutionContext::with_current(crate::context::ExecutionContext::top_is_screen)
            .unwrap_or(false)
}

/// Whether a screen's own code outside a region runs in a preview's runtime now: the framework's render units and the
/// trusted screens' actions around the proposed text, which call only [`unit_allowed`]'s members. A service's body, an
/// entity filter or an ECA rule (whose frame is on top) is not a screen's.
pub(crate) fn unit_restricted() -> bool {
    HELD.with(Cell::get)
        && DEPTH.with(Cell::get) == 0
        && crate::context::ExecutionContext::with_current(crate::context::ExecutionContext::top_is_screen)
            .unwrap_or(false)
}

/// The page's script and stylesheet lists, which the shell's head and footer write as `<script src>` and
/// `<link rel="stylesheet">` (`Footer.html.fancy`): a preview's proposed text reads a copy of each, which is never
/// written back, and does not set one (SEC-AI-102).
pub(crate) const PAGE_LISTS: &[&str] = &[
    "footer_scripts",
    "html_scripts",
    "footer_stylesheets",
    "html_stylesheets",
];

/// Whether `name` is one of the [`PAGE_LISTS`] and the proposed text runs now ([`restricted`]).
pub(crate) fn page_list_guarded(name: &str) -> bool {
    PAGE_LISTS.contains(&name) && restricted()
}

/// The error a member outside the allow-list answers in a region.
pub(crate) fn refusal(path: &str) -> String {
    format!("{path} is not available in a preview of proposed screen text")
}

/// The `ec.user` members a preview's text may call: reads of the user and the clock.
const USER_READS: &[&str] = &[
    "userId",
    "username",
    "hasPermission",
    "isInGroup",
    "isOutsideAccount",
    "getUserGroupIdSet",
    "getPreference",
    "getPreferences",
    "nowTimestamp",
    "timestampMillis",
    "getLocale",
    "getTimeZone",
    "locale",
    "timeZone",
    "userAccount",
];

/// The `sri` members a preview's text may call: reads of the render's state, the field values and the URLs.
const SRI_READS: &[&str] = &[
    "baseLinkUrl",
    "getBaseLinkUrl",
    "uniqueId",
    "encodeHtml",
    "getRenderMode",
    "isAgentRender",
    "isOverlaid",
    "watchRecord",
    "getActiveScreenDef",
    "getScreenUrlInfo",
    "pushContext",
    "popContext",
    "setInContext",
    "pushSingleFormMapContext",
    "getSingleFormMap",
    "getFieldValueString",
    "getFieldValue",
    "getFieldValuePlainString",
    "getFieldValueClass",
    "getFieldValueTexts",
    "getNamedValuePlain",
    "getFieldEntityValue",
    "customFieldText",
    "hasCustomFields",
    "getFieldOptions",
    "getFormHiddenParameters",
    "getSavedFindFullLocation",
    "getUserFormListFinds",
    "getUserDefaultFormListFindId",
    "getThemeIconClass",
    "getCurrentThemeId",
    "getThemeValues",
    "getFieldValidation",
    "getFieldValidationJsRules",
    "getFieldValidationRules",
    "checkCondition",
    "doBoundaryComments",
    "formListColumnCharWidths",
    "formListKeyFields",
    "formListSubRowCount",
    "nodeLit",
    "nodeLitParent",
    "nodeLitChild",
    // urls.rs
    "buildUrl",
    "buildUrlFromTarget",
    "getScreenUrlInstance",
    "getCurrentScreenUrl",
    "makeUrlByType",
    "isAnchorLink",
    "assetVersion",
    "activeInCurrentMenu",
];

/// The `tools` members the allowed facades are built on: the context and its shared map, the lock's own question, the
/// entity definitions a find reads, and the marks of the shim's wrapped objects.
const TOOLS: &[&str] = &[
    // the mark of a wrapped object (a definition, a node, a resource reference): it reads nothing, and the object's own
    // methods are checked by these lists as any other call
    "wrapMark",
    "authzLocked",
    // authorization's reads, which a trusted parent's menu-include or section condition asks (SEC-AI-102)
    "isPermitted",
    "isPermittedOwn",
    "contextPush",
    "contextPop",
    "contextPushContext",
    "contextPopContext",
    "contextRootMap",
    "contextAddRootMap",
    "contextClear",
    "sharedGet",
    "sharedSet",
    "sharedDelete",
    "sharedHas",
    "sharedKeys",
    "isEntityDefined",
    "entityDefinitionInfo",
    "prettyName",
    "camelCaseToPretty",
    "prettyToCamelCase",
    "periodRange",
];

/// The `WebUtilities` members that are pure text functions.
const WEB_UTILITIES: &[&str] = &[
    "encodeHtml",
    "encodeHtmlJsSafe",
    "fieldValuesEncodeHtmlJsSafe",
    "isSafeSinglePathSegment",
    "lastPathSegment",
    "urlParts",
];

/// The `ec.web` members a preview's render units may call: the request's reads, the screen history, and the JSON answer
/// of a data transition (`menuData`). No raw text, file or error response, no session switch.
const UNIT_WEB: &[&str] = &[
    "parameters",
    "requestParameters",
    "savedMessages",
    "savedErrors",
    "savedValidationErrors",
    "errorParameters",
    "multiPartParameters",
    "sessionToken",
    "getHostName",
    "getPageMessages",
    "getScreenHistory",
    "getWebappRootUrl",
    "reservedPaths",
    "reservedSubPaths",
    "saveScreenLastInfo",
    "sendJsonResponse",
    "sendJsonError",
    "getResourceDistinctValue",
];

/// The `tools` members a preview's render units may call beyond [`TOOLS`]: authorization's own questions, the forms'
/// and transitions' definitions, the request's reads, and text helpers. A resource is read only at a component's
/// location ([`location_first`]).
const UNIT_TOOLS: &[&str] = &[
    "authzDisabled",
    "disableAuthz",
    "enableAuthz",
    "isPermitted",
    "isPermittedOwn",
    "artifactStack",
    "stackNameString",
    "getStatusMap",
    "formXml",
    "dbFormXml",
    "valuesFromPlainMap",
    "transitionInfo",
    "secureRequestParameters",
    "getRequestDetails",
    "webRequestInfo",
    "webAttribute",
    "webAttributeNames",
    "webSessionId",
    "webStatus",
    "webHeaderValues",
    "webHeaderNames",
    "webCommitted",
    "getAvailableTimeZones",
    "markdownHtml",
    "cronDescription",
    "isTextFilename",
    "isEditableTextFilename",
    "getRuntimePath",
    "getInstanceId",
    "convertValidateCleanParameters",
];

/// The `tools` members whose first argument is a resource location, which a render unit reads only at a component's.
const LOCATION_FIRST: &[&str] = &[
    "resourceText",
    "resourceTextIn",
    "resourceStream",
    "resourceInfo",
    "resourceRefInfo",
    "resourceStat",
    "resourceEntries",
    "resourceSupportsVersion",
];

/// Whether `first`, a location, is a component's.
fn component_location(first: Option<&str>) -> bool {
    first.is_some_and(|location| location.trim_start().starts_with("component://"))
}

/// Whether the framework's render code and the trusted screens' actions in a preview's runtime may call the host member at
/// census `path`, with `first` its first argument when it is text: the units' own list. It holds what the render needs
/// besides what a preview's text may call ([`allowed`]): every `sri` and `UrlInstance` member (the page is written through
/// `sri`), the request's reads and the JSON answer of a data transition, the conf's values and the render modes,
/// authorization's own questions, the forms' definitions, a component's resources, and the user's visit. Not: a raw
/// response write, header, redirect or error by `ec.web` or `tools`, a file or URL, raw SQL, the caches, the factory's
/// tools, a change of user or time, a job, or another screen's render. Nothing here is reachable by the proposed text: it
/// runs in a region, the host objects are frozen in a preview's runtime, and a value it gives back is data.
pub(crate) fn unit_allowed(path: &str, first: Option<&str>) -> bool {
    if allowed(path) {
        return true;
    }
    let Some((class, name)) = path.rsplit_once('.') else {
        return false;
    };
    match class {
        "sri" | "UrlInstance" | "ec.resource.theme" => true,
        "ec.web" => UNIT_WEB.contains(&name),
        "ec.factory" => matches!(
            name,
            "getConfValue" | "isConfValueSet" | "isConfSecret" | "moquiVersion" | "hasFeature"
        ),
        "ec.screen" => matches!(
            name,
            "isRenderModeValid" | "getMimeTypeByMode" | "isRenderModeText" | "isRenderModeBinary" | "isAgentRender"
        ),
        "ec.user" => matches!(
            name,
            "randomString"
                | "getVisitId"
                | "visitId"
                | "getVisit"
                | "visit"
                | "getVisitorId"
                | "getClientIp"
                | "defaultLocale"
                | "defaultTimeZone"
        ),
        "ec.resource" => name == "template" && component_location(first),
        "System" => {
            matches!(name, "getProperty" | "isPropertySet") && first.is_some_and(|key| key.starts_with("webapp_"))
        }
        "WebUtilities" => true,
        // the qapps shell's client config asks whether the assistant is on (QvtConfig.js)
        "ec.llm" => name == "isEnabled",
        "tools" => UNIT_TOOLS.contains(&name) || (LOCATION_FIRST.contains(&name) && component_location(first)),
        _ => false,
    }
}

/// Whether a preview's proposed text may call the host member at census `path` (`ec.entity.find`,
/// `EntityFind.list`, `ec.service.sync().call`). `disableAuthz` of a find or a service call passes here and is refused
/// by its own check (`host::refuse_locked_authz`).
pub(crate) fn allowed(path: &str) -> bool {
    let Some((class, name)) = path.rsplit_once('.') else {
        return false;
    };
    match class {
        "EntityFind" | "EntityList" | "EntityValue" | "EntityListIterator" | "EntityCondition" => true,
        "ec.entity.conditionFactory" => true,
        "ec.entity" => matches!(name, "find" | "findOneXml" | "makeValue"),
        "ec.service" => matches!(name, "sync" | "callXml"),
        "ec.service.sync()" | "ec.service.sync().callFuture()" => true,
        "ec.message" | "ec.l10n" | "ec.logger" => true,
        "ec.user" => USER_READS.contains(&name),
        "ec.user.context" => matches!(name, "read" | "names"),
        // a conf value, which a trusted parent's default-menu-include reads; a secret one reads as null
        "ec.factory" => name == "getConfValue",
        "global" | "StringUtilities" | "CollectionUtilities" => true,
        "WebUtilities" => WEB_UTILITIES.contains(&name),
        "UrlInstance" => true,
        "sri" => SRI_READS.contains(&name),
        "tools" => TOOLS.contains(&name),
        // what JSON.stringify asks of the mark in a wrapped object
        "WrapMark" => name == "toJSON",
        _ => false,
    }
}
