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

//! `moqui lint --screens`: every expression site in screen and form XML must parse as JavaScript,
//! and the Groovy idioms that survive are classified per file. This is the pre-scan for the screen
//! trees. FreeMarker bodies of `<text template="true">` are listed and not parsed.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use moqui_lib::node::MNode;

use moqui_core::context::Error;
use moqui_core::script::untrusted;

/// Elements that hold XML actions. The generated script of each must parse.
const ACTION_CONTAINERS: &[&str] = &[
    "actions",
    "always-actions",
    "pre-actions",
    "row-actions",
    "preview",
    "take-back",
];

/// Action elements that appear outside a container, such as a transition's `service-call`.
const LOOSE_ACTIONS: &[&str] = &[
    "service-call",
    "entity-find",
    "entity-find-one",
    "entity-find-count",
    "script",
];

/// Screens that stay Groovy for now, by path suffix and reason. They are listed in the report and not scanned. None
/// are left: the speed test and the SQL runners became JavaScript in phase 11.
pub const KNOWN_EXCLUSIONS: &[(&str, &str)] = &[];

/// Whether a file of this root element is a screen or form file the lint reads.
pub(crate) fn lints_root(name: &str) -> bool {
    ROOTS.contains(&name)
}

/// Root elements of screen and form XML files.
const ROOTS: &[&str] = &[
    "screen",
    "screen-extend",
    "forms",
    "widget-template",
    "widget-templates",
];

const JS_GLOBALS: &[&str] = &[
    "Math", "JSON", "Object", "Array", "Number", "String", "Date", "Boolean", "Symbol", "Map", "Set", "Intl",
    "Reflect", "Promise", "BigInt", "RegExp", "Error",
];

/// Statics the script runtime defines as globals besides the JavaScript ones, so a call on them is not Java.
const HOST_STATICS: &[&str] = &["ResourceReference"];

/// Java collection methods that have no JavaScript meaning.
const COLLECTION_METHODS: &[&str] = &[
    ".size()",
    ".isEmpty()",
    ".contains(",
    ".containsKey(",
    ".keySet()",
    ".entrySet()",
    ".put(",
    ".toList()",
    ".getAt(",
    ".equals(",
];

/// Methods that are Java collection calls in Groovy and also the host decimal, `Set`, or `ec.context` API in a port.
/// They cannot be told apart without types, so they are counted and not flagged.
const ADD_METHODS: &[&str] = &[".add(", ".addAll(", ".putAll("];

/// A Groovy idiom and whether the text still runs as JavaScript when it is present.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Idiom {
    Elvis,
    EmptyCollectionTruthiness,
    Range,
    Closure,
    GString,
    GStringDollarName,
    RegexOperator,
    DecimalLiteral,
    /// `1.5`: a `BigDecimal` in Groovy and a number in JavaScript, so it is valid and may differ in arithmetic.
    DecimalPointLiteral,
    BigDecimal,
    /// `.setScale(n, 'MODE')` is the host decimal API.
    SetScale,
    NewType,
    /// `new Date`, `new Set` and the other JavaScript classes.
    NewJsType,
    MapLiteral,
    ListStar,
    AsCast,
    InOperator,
    Def,
    StaticClass,
    QuotedProperty,
    CollectionMethod,
    /// `.add(`, `.addAll(` and `.putAll(`.
    AddCall,
    Catch,
    /// `catch (e)`, which is JavaScript. `catch (Exception e)` is [`Idiom::Catch`].
    CatchBare,
    SafeNavigation,
    ContextPlus,
    /// A call on a global the host defines, such as `ResourceReference.isTextFilename(..)`.
    HostStatic,
    /// A host decimal under `<`, `>`, `==`, `!=`, `!x`, `x ||`, `x ? :` or an arithmetic operator. The value is always
    /// truthy and its `valueOf` throws, so the test or the arithmetic does not do what Groovy did.
    DecimalOperator,
    /// `push`, `add`, `first()`, `each(` and the like on an `entity-find` result, which is a read-only host list.
    FindListMutation,
    /// `x in list` on an array, which JavaScript reads as an index test.
    InOnList,
    /// A `const` or `let` of a name another `<script>` of the same service already declares at the function level of
    /// the generated script, which JavaScript refuses to run.
    DuplicateDeclaration,
    /// `.replaceAll('[^a-z]+', '')` and the like: Java reads the string as a regular expression, JavaScript as text.
    StringAsRegex,
    /// `==` or `!=` between an entity value copied with `cloneValue()` and another value: Groovy compared the fields,
    /// JavaScript compares identity, so the test is never true. `a.equals(b)` compares the fields.
    EntityValueIdentity,
}

/// How an idiom counts in a report.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Runs as JavaScript and means the same. Counted in the totals and not flagged.
    Valid,
    /// Looks like JavaScript and probably misbehaves at run time.
    Hazard,
    /// Groovy or Java that has to be rewritten.
    Groovy,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Severity::Valid => "valid JavaScript",
            Severity::Hazard => "hazard",
            Severity::Groovy => "groovy",
        }
    }
}

impl Idiom {
    pub fn name(self) -> &'static str {
        match self {
            Idiom::Elvis => "elvis",
            Idiom::EmptyCollectionTruthiness => "empty-collection-truthiness",
            Idiom::Range => "range",
            Idiom::Closure => "closure",
            Idiom::GString => "gstring",
            Idiom::GStringDollarName => "gstring-dollar-name",
            Idiom::RegexOperator => "regex-operator",
            Idiom::DecimalLiteral => "decimal-literal",
            Idiom::DecimalPointLiteral => "decimal-point-literal",
            Idiom::BigDecimal => "bigdecimal",
            Idiom::SetScale => "set-scale",
            Idiom::NewType => "new-type",
            Idiom::NewJsType => "new-js-type",
            Idiom::MapLiteral => "map-literal",
            Idiom::ListStar => "list-star",
            Idiom::AsCast => "as-cast",
            Idiom::InOperator => "in-operator",
            Idiom::Def => "def",
            Idiom::StaticClass => "static-class",
            Idiom::QuotedProperty => "quoted-property",
            Idiom::CollectionMethod => "collection-method",
            Idiom::AddCall => "add-call",
            Idiom::Catch => "catch",
            Idiom::CatchBare => "catch-bare",
            Idiom::SafeNavigation => "safe-navigation",
            Idiom::ContextPlus => "context-plus",
            Idiom::HostStatic => "host-static",
            Idiom::DecimalOperator => "decimal-operator",
            Idiom::FindListMutation => "find-list-mutation",
            Idiom::InOnList => "in-on-list",
            Idiom::DuplicateDeclaration => "duplicate-declaration",
            Idiom::StringAsRegex => "string-as-regex",
            Idiom::EntityValueIdentity => "entity-value-identity",
        }
    }

    pub fn severity(self) -> Severity {
        match self {
            Idiom::SafeNavigation
            | Idiom::DecimalPointLiteral
            | Idiom::SetScale
            | Idiom::NewJsType
            | Idiom::AddCall
            | Idiom::CatchBare
            | Idiom::HostStatic => Severity::Valid,
            Idiom::DecimalOperator
            | Idiom::FindListMutation
            | Idiom::InOnList
            | Idiom::EmptyCollectionTruthiness
            | Idiom::DuplicateDeclaration
            | Idiom::EntityValueIdentity => Severity::Hazard,
            _ => Severity::Groovy,
        }
    }

    /// Groovy or a hazard: what a default report flags.
    pub fn is_groovy(self) -> bool {
        self.severity() != Severity::Valid
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteKind {
    /// An attribute that is a whole expression.
    Expression,
    /// A `${...}` inside plain attribute text, which is a JsTemplateLiteral.
    Template,
    /// A `<script>` or `<expression>` body.
    Script,
}

#[derive(Clone, Debug)]
pub struct Site {
    pub line: u32,
    pub element: String,
    pub attribute: String,
    pub kind: SiteKind,
    pub text: String,
    pub error: Option<String>,
    /// Why the text was not parsed (too large, or its check could not run): a warning, not a pass.
    pub unchecked: Option<String>,
    pub idioms: Vec<(Idiom, String)>,
}

impl Site {
    /// A parse failure, a Groovy idiom or a hazard. With `all`, also an idiom that is valid JavaScript.
    fn flagged(&self, all: bool) -> bool {
        self.error.is_some() || self.idioms.iter().any(|(idiom, _)| all || idiom.is_groovy())
    }
}

#[derive(Clone, Debug)]
pub struct FtlRef {
    pub line: u32,
    pub element: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default)]
pub struct FileReport {
    pub path: PathBuf,
    pub sites: Vec<Site>,
    pub generated_errors: Vec<(u32, String)>,
    /// Actions and conditions whose generated script was not checked (too large, or the check could not run).
    pub unchecked: Vec<(u32, String)>,
    /// `.ftl` locations. They are listed and not compiled.
    pub ftl: Vec<FtlRef>,
    /// Inline template bodies that compile in the fancy dialect.
    pub dialect_bodies: usize,
    /// Inline template bodies that do not compile, such as leftover FreeMarker.
    pub template_errors: Vec<(u32, String)>,
    /// Browser-only parts of a screen the tui mode renders: a `qvt` or `qvue` text with no `tui` text beside it, or a
    /// `qvue` screen without `tui` in its modes (D10). Information: a browser-only screen is allowed.
    pub tui_missing: Vec<(u32, String)>,
    /// `tui` text bodies with a `${` that is not inside `JSON.stringify(`, which can write a value that breaks the JSON.
    pub tui_unsafe: Vec<u32>,
    /// Elements of a screen's widgets that no macro names, often a typo: a render logs each and writes a placeholder.
    pub unknown_elements: Vec<(u32, String)>,
    /// Fields of a form named for an element property the Vue runtime reads (`tagName`, `style`, `parentNode`): a form's
    /// named control replaces the property on the form element, and the form does not render ([`scan_form_field_names`],
    /// BOSS PR-UI-041). A failure.
    pub shadowing_fields: Vec<(u32, String)>,
    /// Transitions read as reads that are not, and links that make a write a GET ([`scan_transition_reads`],
    /// Big-Reviews1 A2-4): a read-only transition (`read-only="true"` or `method="get"`) whose single service writes by
    /// its verb, and an `anchor` or `anchor-button` link to a transition of the file with actions that is not read-only,
    /// which the server answers 400 with its parameters on the URL. A failure.
    pub transition_reads: Vec<(u32, String)>,
    /// Paged form-lists whose page keys the screen sets under another name ([`scan_page_keys`], Big-Reviews1 1.10): a
    /// `paginate="true"` list `slipRows` with no `slipRowsCount` or `slipRowsPageMaxIndex` set while `payslipsPageMaxIndex`
    /// is, so the page bar, which reads the list's own keys, is never drawn and the rows past the first page cannot be
    /// reached. A failure.
    pub page_keys: Vec<(u32, String)>,
    /// Fields of a list's bulk actions with the name of a parameter of the screen ([`crate::in_place_lint`]): the transition's
    /// answer (`url="."`) then shows the list for the value typed. A failure.
    pub bulk_parameters: Vec<(u32, String)>,
    /// Parameters of an answer or a link with `value=""`, which have the context's value by their name
    /// ([`crate::in_place_lint::empty_parameters`]). A failure.
    pub empty_parameters: Vec<(u32, String)>,
    /// Names in a form-list's `key-fields` that do not tell which record a row is ([`crate::in_place_lint::key_fields`]). A
    /// failure.
    pub key_fields: Vec<(u32, String)>,
    /// What the checks of [`Self::bulk_parameters`] and [`Self::key_fields`] read of the file.
    pub(crate) bulk: crate::in_place_lint::Bulk,
    /// Declared actions and panels that are not valid ([`moqui_core::screen::ext::problems`]): the load logs each and leaves
    /// it out, so the item is never shown. A failure.
    pub ext_items: Vec<(u32, String)>,
    /// Attributes the XSD does not define on their element (`<container condition>`), which the renderers ignore: the
    /// schema.unknown-attribute warning of `moqui check`. A warning, not a failure, as every schema finding is: the XSD
    /// may lag what the framework reads.
    pub unknown_attributes: Vec<(u32, String)>,
    /// Containers, boxes, rows and sections of a screen with no `name` or `id`, which a `screen-extend` cannot anchor
    /// to (plans/archive/design-dev-aide.md F16). Information: an upstream screen names the places sites extend.
    pub unnamed_anchors: Vec<(u32, String)>,
    /// `client-context` names that the actions element they are on never sets or mentions ([`scan_client_context`]):
    /// a typo, or a name that is set elsewhere and sent anyway if the context has it. A warning.
    pub client_context_gaps: Vec<(u32, String)>,
    /// `plain-screen-link`: a `link` or `image` with `url-type="plain"` whose `url` is a screen path, a literal
    /// `//Name...` or an expression reading `sharedLinks`, `appLinks` or `linkBase` ([`scan_plain_screen_links`]). A
    /// plain url is written as it is, so the browser reads `//People/...` as a host. A warning.
    pub plain_screen_links: Vec<(u32, String)>,
    /// Written form attributes equal to the default under the old answers and the new, as (line,
    /// `element@attribute="value"`) ([`crate::form_defaults::written_defaults`], Big-Reviews1 4.3). A warning, counted by
    /// attribute: `moqui lint --report-defaults` lists the sites.
    pub written_defaults: Vec<(u32, String)>,
    /// Form-list attributes that contradict each other ([`crate::form_defaults::contradictions`]): `skip-form="true"`
    /// with a transition, or with `multi="true"`. A warning.
    pub form_contradictions: Vec<(u32, String)>,
    /// Screen action keys (`shortcut`) that never act: not one character, a key the clients keep, in a form-list row,
    /// or the second of a key in its scope ([`crate::shortcut_lint`]). A warning.
    pub shortcut_findings: Vec<(u32, String)>,
    /// The keys of the screen's own scope that act, and its `subscreens-item` locations: read across the files
    /// ([`crate::shortcut_lint::across`]) for a key a screen above it on the same page has.
    pub(crate) screen_keys: Vec<(char, u32)>,
    pub(crate) subscreen_locations: Vec<String>,
    /// It draws its subscreens in itself (`subscreens-active`, `subscreens-panel`), and it is drawn alone (`standalone`).
    pub(crate) draws_subscreens: bool,
    pub(crate) standalone: bool,
    /// Lines of comments that hold `--` (a nested `<!--` among them), which this reader takes and other XML parsers
    /// refuse the whole file for ([`moqui_lib::node::malformed_comments`]).
    pub malformed_comments: Vec<u32>,
    /// What the file's checks may still spend: the narrowing re-checks and bytes left, and when its time is up.
    pub(crate) budget: CheckBudget,
}

/// The checks one file may still spend ([`FileReport::budget`]): re-checks of descendants to name a failing element,
/// their XML in all, and the time for all its generated scripts ([`untrusted::FILE_BUDGET`]).
#[derive(Clone, Debug)]
pub(crate) struct CheckBudget {
    narrow_checks: usize,
    narrow_bytes: usize,
    until: std::time::Instant,
    /// The time ran out and that was said.
    spent: bool,
}

impl Default for CheckBudget {
    fn default() -> Self {
        Self {
            narrow_checks: NARROW_CHECKS,
            narrow_bytes: NARROW_BYTES,
            until: std::time::Instant::now() + untrusted::FILE_BUDGET,
            spent: false,
        }
    }
}

/// Whether the file's time for its checks is up; the first time it is, that is noted at `node`.
fn out_of_time(node: &MNode, file: &mut FileReport) -> bool {
    if std::time::Instant::now() < file.budget.until {
        return false;
    }
    if !file.budget.spent {
        file.budget.spent = true;
        file.unchecked.push((
            node.line(),
            format!(
                "{} and what follows not checked: over the {} s a file's checks may take",
                node.name(),
                untrusted::FILE_BUDGET.as_secs()
            ),
        ));
    }
    true
}

#[derive(Clone, Debug, Default)]
pub struct ScreenLintReport {
    pub files: Vec<FileReport>,
    /// Path and reason of each file that matched [`KNOWN_EXCLUSIONS`].
    pub excluded: Vec<(PathBuf, &'static str)>,
    /// `.groovy` files under the roots of a Groovy lint. They are listed and not parsed.
    pub groovy_files: Vec<PathBuf>,
    /// XML files a Groovy lint could not parse, with the error.
    pub unparsed: Vec<(PathBuf, String)>,
    /// The first line of the rendered report. Empty is the screen lint's.
    pub title: &'static str,
    /// Flag and list the sites that hold only idioms that are valid JavaScript (`lint --groovy --all`).
    pub show_all: bool,
}

impl ScreenLintReport {
    pub fn site_count(&self) -> usize {
        self.files.iter().map(|file| file.sites.len()).sum()
    }

    /// One line per parse failure: a site that is not JavaScript, or an action block whose
    /// generated script does not parse.
    pub fn failures(&self) -> Vec<String> {
        let mut out = Vec::new();
        for file in &self.files {
            for site in &file.sites {
                if let Some(error) = &site.error {
                    out.push(format!(
                        "{}:{} {}@{}: {error}",
                        file.path.display(),
                        site.line,
                        site.element,
                        site.attribute
                    ));
                }
            }
            for (line, name) in &file.unknown_elements {
                out.push(format!(
                    "{}:{line} {name}: no screen macro names this element, so it renders as a placeholder",
                    file.path.display()
                ));
            }
            for (line, name) in &file.shadowing_fields {
                out.push(format!(
                    "{}:{line} form field {name}: a form's control of this name replaces the form element's {name}, \
                     which the browser client reads, so the form does not render; rename the field",
                    file.path.display()
                ));
            }
            for (line, detail) in file
                .transition_reads
                .iter()
                .chain(&file.page_keys)
                .chain(&file.bulk_parameters)
                .chain(&file.empty_parameters)
                .chain(&file.key_fields)
                .chain(&file.ext_items)
            {
                out.push(format!("{}:{line} {detail}", file.path.display()));
            }
            for (line, error) in file.generated_errors.iter().chain(&file.template_errors) {
                out.push(format!("{}:{line} {error}", file.path.display()));
            }
            for line in &file.malformed_comments {
                out.push(format!(
                    "{}:{line} a comment holds `--` (or opens another `<!--` before it ends), which other XML parsers \
                     refuse the file for",
                    file.path.display()
                ));
            }
        }
        out
    }

    /// Sites per idiom, and the number of files holding each.
    pub fn idiom_totals(&self) -> BTreeMap<Idiom, (usize, usize)> {
        let mut totals: BTreeMap<Idiom, (usize, BTreeSet<usize>)> = BTreeMap::new();
        for (index, file) in self.files.iter().enumerate() {
            for site in &file.sites {
                let kinds: BTreeSet<Idiom> = site.idioms.iter().map(|(idiom, _)| *idiom).collect();
                for idiom in kinds {
                    let entry = totals.entry(idiom).or_default();
                    entry.0 += 1;
                    entry.1.insert(index);
                }
            }
        }
        totals
            .into_iter()
            .map(|(idiom, (n, files))| (idiom, (n, files.len())))
            .collect()
    }

    /// Sites that still hold a Groovy idiom or a hazard, or fail to parse.
    pub fn flagged_count(&self) -> usize {
        self.files
            .iter()
            .map(|file| file.sites.iter().filter(|site| site.flagged(self.show_all)).count())
            .sum()
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        let failures = self.failures();
        let ftl: usize = self.files.iter().map(|file| file.ftl.len()).sum();
        let dialect: usize = self.files.iter().map(|file| file.dialect_bodies).sum();
        let _ = writeln!(
            out,
            "{}",
            if self.title.is_empty() {
                "Screen expression lint"
            } else {
                self.title
            }
        );
        let _ = writeln!(
            out,
            "files scanned: {} (excluded: {})",
            self.files.len(),
            self.excluded.len()
        );
        let _ = writeln!(out, "expression sites: {}", self.site_count());
        let site_failures: usize = self
            .files
            .iter()
            .map(|file| file.sites.iter().filter(|site| site.error.is_some()).count())
            .sum();
        let _ = writeln!(
            out,
            "parse failures: {} (site: {site_failures}, other: {})",
            failures.len(),
            failures.len() - site_failures
        );
        let _ = writeln!(
            out,
            "sites with a Groovy idiom, hazard or failure{}: {}",
            if self.show_all {
                " (or valid JavaScript idiom)"
            } else {
                ""
            },
            self.flagged_count()
        );
        let _ = writeln!(out, "fancy template bodies compiled: {dialect}");
        let _ = writeln!(out, "FreeMarker template locations (not compiled): {ftl}");
        let _ = writeln!(out, "\nIdiom totals (sites, files)");
        for severity in [Severity::Groovy, Severity::Hazard, Severity::Valid] {
            let totals: Vec<_> = self
                .idiom_totals()
                .into_iter()
                .filter(|(idiom, _)| idiom.severity() == severity)
                .collect();
            if totals.is_empty() {
                continue;
            }
            let note = if severity == Severity::Valid && !self.show_all {
                ", not flagged"
            } else {
                ""
            };
            let _ = writeln!(out, " {}{note}", severity.name());
            for (idiom, (sites, files)) in totals {
                let _ = writeln!(out, "  {:<30} {sites:>5} {files:>5}", idiom.name());
            }
        }
        let _ = writeln!(out, "\nParse failures");
        for failure in &failures {
            let _ = writeln!(out, "  {failure}");
        }
        if !self.groovy_files.is_empty() || !self.unparsed.is_empty() {
            let _ = writeln!(out, "\nGroovy files (not parsed): {}", self.groovy_files.len());
            for path in &self.groovy_files {
                let _ = writeln!(out, "  {}", path.display());
            }
            let _ = writeln!(out, "\nXML files that do not parse: {}", self.unparsed.len());
            for (path, error) in &self.unparsed {
                let _ = writeln!(out, "  {}: {error}", path.display());
            }
        }
        // The tui worklist is the screen lint's; a Groovy pre-scan reports only what is left to convert.
        if self.title.is_empty() {
            let missing: usize = self.files.iter().map(|file| file.tui_missing.len()).sum();
            let unsafe_texts: usize = self.files.iter().map(|file| file.tui_unsafe.len()).sum();
            let screens = self.files.iter().filter(|file| !file.tui_missing.is_empty()).count();
            let _ = writeln!(
                out,
                "\nTUI worklist: {missing} browser-only part(s) in {screens} screen(s) with no tui text (information)"
            );
            for file in &self.files {
                for (line, detail) in &file.tui_missing {
                    let _ = writeln!(out, "  {}:{line} {detail}", file.path.display());
                }
            }
            let _ = writeln!(
                out,
                "\nTUI texts with a ${{}} outside JSON.stringify(), which can break the JSON: {unsafe_texts}"
            );
            for file in &self.files {
                for line in &file.tui_unsafe {
                    let _ = writeln!(out, "  {}:{line}", file.path.display());
                }
            }
        }
        if self.title.is_empty() {
            let unknown: usize = self.files.iter().map(|file| file.unknown_attributes.len()).sum();
            let screens = self
                .files
                .iter()
                .filter(|file| !file.unknown_attributes.is_empty())
                .count();
            let _ = writeln!(
                out,
                "\nAttributes the XSD does not define: {unknown} in {screens} file(s), which the renderers ignore (warning)"
            );
            for file in &self.files {
                for (line, detail) in &file.unknown_attributes {
                    let _ = writeln!(out, "  {}:{line} {detail}", file.path.display());
                }
            }
            let unnamed: usize = self.files.iter().map(|file| file.unnamed_anchors.len()).sum();
            let screens = self
                .files
                .iter()
                .filter(|file| !file.unnamed_anchors.is_empty())
                .count();
            let _ = writeln!(
                out,
                "\nExtension anchors: {unnamed} container(s) and section(s) with no name or id in {screens} screen(s), \
                 which a screen-extend cannot anchor to (information)"
            );
            for file in &self.files {
                for (line, element) in &file.unnamed_anchors {
                    let _ = writeln!(out, "  {}:{line} {element}", file.path.display());
                }
            }
            let gaps: usize = self.files.iter().map(|file| file.client_context_gaps.len()).sum();
            let _ = writeln!(
                out,
                "\nclient-context names their actions never set: {gaps}, sent to a server-static screen's client only \
                 when the context has them (warning)"
            );
            for file in &self.files {
                for (line, detail) in &file.client_context_gaps {
                    let _ = writeln!(out, "  {}:{line} {detail}", file.path.display());
                }
            }
            let plain: usize = self.files.iter().map(|file| file.plain_screen_links.len()).sum();
            let _ = writeln!(
                out,
                "\nplain-screen-link: {plain} plain url(s) that are screen paths, which the browser reads as a host \
                 (warning)"
            );
            for file in &self.files {
                for (line, detail) in &file.plain_screen_links {
                    let _ = writeln!(out, "  {}:{line} {detail}", file.path.display());
                }
            }
            let mut written: BTreeMap<String, usize> = BTreeMap::new();
            for file in &self.files {
                for (_, detail) in &file.written_defaults {
                    *written.entry(detail.clone()).or_default() += 1;
                }
            }
            let total: usize = written.values().sum();
            let _ = writeln!(
                out,
                "\nForm attributes written with their default, before the 4.3 flip and after: {total}, which say nothing \
                 (warning; moqui lint --report-defaults lists them)"
            );
            for (detail, count) in &written {
                let _ = writeln!(out, "  {detail}: {count}");
            }
            let contradictions: usize = self.files.iter().map(|file| file.form_contradictions.len()).sum();
            let _ = writeln!(
                out,
                "\nForm-list attributes that contradict each other: {contradictions} (warning)"
            );
            for file in &self.files {
                for (line, detail) in &file.form_contradictions {
                    let _ = writeln!(out, "  {}:{line} {detail}", file.path.display());
                }
            }
            let keys: usize = self.files.iter().map(|file| file.shortcut_findings.len()).sum();
            let _ = writeln!(out, "\nScreen action keys (shortcut) that never act: {keys} (warning)");
            for file in &self.files {
                for (line, detail) in &file.shortcut_findings {
                    let _ = writeln!(out, "  {}:{line} {detail}", file.path.display());
                }
            }
        }
        let _ = writeln!(out, "\nKnown exclusions (not scanned)");
        for (path, reason) in &self.excluded {
            let _ = writeln!(out, "  {}: {reason}", path.display());
        }
        let _ = writeln!(out, "\nFreeMarker");
        for file in &self.files {
            for item in &file.ftl {
                let _ = writeln!(
                    out,
                    "  {}:{} {} {}",
                    file.path.display(),
                    item.line,
                    item.element,
                    item.detail
                );
            }
        }
        let _ = writeln!(out, "\nPer file (flagged sites only; before text)");
        for file in &self.files {
            let flagged: Vec<&Site> = file.sites.iter().filter(|site| site.flagged(self.show_all)).collect();
            if flagged.is_empty() {
                continue;
            }
            let _ = writeln!(
                out,
                "\n{} ({} sites, {} flagged)",
                file.path.display(),
                file.sites.len(),
                flagged.len()
            );
            for site in flagged {
                let idioms: Vec<&str> = site.idioms.iter().map(|(idiom, _)| idiom.name()).collect();
                let _ = writeln!(
                    out,
                    "  {}: {}@{} [{}] {}",
                    site.line,
                    site.element,
                    site.attribute,
                    idioms.join(","),
                    site.error.as_deref().unwrap_or("")
                );
                let _ = writeln!(out, "      before: {}", one_line(&site.text));
            }
        }
        out
    }
}

/// Scan the roots. A root that is a file is scanned as is. A directory is walked for XML files.
/// Under `runtime` style roots only paths with a `screen`, `template` or `screen-extend` directory component count, so
/// service and data XML is skipped. A file under `template` is a screen only by its root (the target of a
/// `section-include` or `transition-include`): one there that does not parse or has another root is not a screen.
///
/// # Errors
///
/// Returns an error when a directory cannot be read or an XML file does not parse.
pub fn lint_screens(roots: &[PathBuf]) -> Result<ScreenLintReport, Error> {
    // the whole walk on one check's thread, sized for the largest unit a check reads: each file's checks run there,
    // inline, and share its parser and the actions generator's engine; when it is busy or does not start, here
    match untrusted::run(untrusted::MAX_CHECKED, untrusted::MAX_CHECKED, || {
        lint_screens_here(roots)
    }) {
        untrusted::Bounded::Done(report) => report,
        _ => lint_screens_here(roots),
    }
}

fn lint_screens_here(roots: &[PathBuf]) -> Result<ScreenLintReport, Error> {
    let mut paths = collect_screen_files(roots)?;
    paths.sort();
    paths.dedup();
    let mut report = ScreenLintReport::default();
    let (names, opaque) = moqui_core::screen::generate::widget_vocabulary()?;
    for path in paths {
        if let Some((_, reason)) = KNOWN_EXCLUSIONS.iter().find(|(suffix, _)| path.ends_with(suffix)) {
            report.excluded.push((path, reason));
            continue;
        }
        let text = std::fs::read_to_string(&path).map_err(|err| Error::new(format!("{}: {err}", path.display())))?;
        let scanned = scan_screen_text(path.clone(), &text, &names, &opaque);
        let scanned = if is_template(&path) {
            scanned.unwrap_or(None)
        } else {
            scanned?
        };
        if let Some(file) = scanned {
            report.files.push(file);
        }
    }
    across_files(&mut report.files);
    Ok(report)
}

/// The checks that read more than one file: a screen key a screen above on the same page has ([`crate::shortcut_lint::across`]),
/// a bulk action's field named as a parameter of the screen that shows it ([`crate::in_place_lint::across`]), and a list's
/// `key-fields` with those of the list it extends ([`crate::in_place_lint::key_fields`]).
pub(crate) fn across_files(files: &mut [FileReport]) {
    let found = {
        let keys: Vec<crate::shortcut_lint::ScreenKeys<'_>> = files
            .iter()
            .map(|file| crate::shortcut_lint::ScreenKeys {
                path: &file.path,
                keys: &file.screen_keys,
                subscreens: &file.subscreen_locations,
                draws_subscreens: file.draws_subscreens,
                standalone: file.standalone,
            })
            .collect();
        crate::shortcut_lint::across(&keys)
    };
    let (bulk, key_fields) = {
        let files: Vec<_> = files.iter().map(|file| (file.path.as_path(), &file.bulk)).collect();
        (
            crate::in_place_lint::across(&files),
            crate::in_place_lint::key_fields(&files),
        )
    };
    for file in files.iter_mut() {
        file.bulk_parameters.clear();
        file.key_fields.clear();
    }
    for (at, line, detail) in key_fields {
        files[at].key_fields.push((line, detail));
    }
    // in the order of their lines
    for (at, line, detail) in bulk {
        files[at].bulk_parameters.push((line, detail));
    }
    for (at, line, detail) in found {
        files[at].shortcut_findings.push((line, detail));
        files[at].shortcut_findings.sort_by_key(|(line, _)| *line);
    }
}

/// The screen lint of one file's text (an editor's unsaved buffer, or a file on disk): `None` when its root is not a
/// screen, form or widget template.
///
/// # Errors
///
/// Returns an error when the text does not parse as XML.
pub fn lint_screen_text(path: &Path, text: &str) -> Result<Option<FileReport>, Error> {
    let (names, opaque) = moqui_core::screen::generate::widget_vocabulary()?;
    scan_screen_text(path.to_path_buf(), text, &names, &opaque)
}

fn scan_screen_text(
    path: PathBuf,
    text: &str,
    names: &HashSet<String>,
    opaque: &HashSet<String>,
) -> Result<Option<FileReport>, Error> {
    let root = MNode::parse_text(&path.display().to_string(), text)?;
    if !ROOTS.contains(&root.name().as_str()) {
        return Ok(None);
    }
    let mut file = FileReport {
        path,
        malformed_comments: moqui_lib::node::malformed_comments(text),
        ..FileReport::default()
    };
    // an app home's widgets are read as the sections they stand for, as the screen's load writes them; an attribute
    // not of its form is the load's error
    if moqui_core::screen::home_widgets::has_home_widgets(&root) {
        if let Err(err) = moqui_core::screen::home_widgets::expand(&root, &file.path.display().to_string()) {
            file.generated_errors.push((root.line(), err.to_string()));
        }
    }
    scan_node(&root, false, &mut file);
    scan_widgets(&root, names, opaque, &mut file);
    let xsd_dir = moqui_core::context::framework_dir().join("xsd");
    for problem in crate::check::schema_problems(&xsd_dir, &root, "", text) {
        if problem.rule == "schema.unknown-attribute" {
            // the detail alone ("<container> has no attribute condition"), without the rule's sentence
            let detail = problem
                .message
                .split_once(": ")
                .map_or(problem.message.as_str(), |(detail, _)| detail);
            file.unknown_attributes.push((problem.line, detail.to_string()));
        }
    }
    crate::lint_hazards::refine(&root, &mut file);
    scan_client_context(&root, &mut file);
    scan_plain_screen_links(&root, &mut file);
    scan_transition_reads(&root, &mut file);
    scan_page_keys(&root, &mut file);
    file.ext_items = moqui_core::screen::ext::problems(&root)
        .into_iter()
        .map(|(line, problem)| (line, format!("{problem}; the screen leaves it out")))
        .collect();
    scan_form_field_names(&root, &mut file);
    file.empty_parameters = crate::in_place_lint::empty_parameters(&root);
    file.written_defaults = crate::form_defaults::written_defaults(&root);
    file.form_contradictions = crate::form_defaults::contradictions(&root);
    scan_list_priorities(&root, &mut file);
    crate::shortcut_lint::scan(&root, &mut file.shortcut_findings);
    if root.has_name("screen") {
        file.unknown_attributes
            .extend(crate::in_place_lint::static_screen(&root));
        file.bulk = crate::in_place_lint::scan(&root);
        // what the file decides alone; with the others, `across_files` says it again with what they have
        file.bulk_parameters = crate::in_place_lint::across(&[(file.path.as_path(), &file.bulk)])
            .into_iter()
            .map(|(_, line, detail)| (line, detail))
            .collect();
        file.key_fields = crate::in_place_lint::key_fields(&[(file.path.as_path(), &file.bulk)])
            .into_iter()
            .map(|(_, line, detail)| (line, detail))
            .collect();
        file.screen_keys = crate::shortcut_lint::screen_keys(&root);
        file.subscreen_locations = crate::shortcut_lint::subscreen_locations(&root);
        file.draws_subscreens = crate::shortcut_lint::draws_subscreens(&root);
        file.standalone = root.attribute_is("standalone", "true");
    }
    // a template's sections are included into screens, which render its browser-only parts in place: they go on the TUI
    // worklist as its own (no includer's file holds them); its anchors are its includers'
    if root.has_name("screen") {
        scan_tui(&root, &mut file);
        if !is_template(&file.path) {
            scan_anchors(&root, &mut file);
        }
    }
    Ok(Some(file))
}

/// Element properties the Vue runtime reads or calls on any element it patches. On a `<form>` a control of the same
/// name takes the property's place (the form's named properties override its own), so Vue breaks on the form.
const ELEMENT_PROPERTIES: &[&str] = &[
    "tagName",
    "nodeName",
    "nodeType",
    "namespaceURI",
    "ownerDocument",
    "parentNode",
    "childNodes",
    "firstChild",
    "nextSibling",
    "className",
    "classList",
    "style",
    "textContent",
    "getAttribute",
    "setAttribute",
    "removeAttribute",
    "addEventListener",
];

/// Each field of a form element (a `form-single`, or a `form-list` that is not `skip-form`) named for an
/// [`ELEMENT_PROPERTIES`] entry. A `skip-form` list renders no `<form>`, so its fields are not checked; whether a list
/// is one is the renderers' rule ([`moqui_lib::form_defaults::skip_form`]).
fn scan_form_field_names(node: &MNode, file: &mut FileReport) {
    for child in node.child_iter() {
        let is_form = child.has_name("form-single")
            || (child.has_name("form-list")
                && !moqui_lib::form_defaults::skip_form(
                    child.attribute("skip-form").as_deref(),
                    child
                        .attribute("transition")
                        .is_some_and(|transition| !transition.is_empty()),
                    moqui_lib::form_defaults::FORM_DEFAULTS_V2,
                ));
        if is_form {
            for field in child.child_iter().filter(|field| field.has_name("field")) {
                if let Some(name) = field.attribute("name") {
                    if ELEMENT_PROPERTIES.contains(&name.as_str()) {
                        file.shadowing_fields.push((field.line(), name.to_string()));
                    }
                }
            }
        }
        scan_form_field_names(&child, file);
    }
}

/// A field's `priority` (columns chosen by width, docs/ui/Qvt-Client.md "Lists by width") is a form-list field's only, and a
/// positive integer; elsewhere, or as other text, the browser ignores it. Listed with the attributes the XSD does not define (a
/// warning), as the XSD's `field` type is one element name for both forms.
fn scan_list_priorities(node: &MNode, file: &mut FileReport) {
    for child in node.child_iter() {
        if child.has_name("field") {
            if let Some(priority) = child.attribute("priority") {
                let in_list = node.has_name("form-list");
                let valid = priority.trim().parse::<u32>().is_ok_and(|value| value > 0);
                if !in_list {
                    file.unknown_attributes.push((
                        child.line(),
                        format!("<field> priority is a form-list field's only, not a {}'s", node.name()),
                    ));
                } else if !valid {
                    file.unknown_attributes.push((
                        child.line(),
                        format!("<field> priority {priority} is not a positive integer"),
                    ));
                }
            }
        }
        scan_list_priorities(&child, file);
    }
}

/// The elements whose `client-context` names what their actions send to a server-static screen's client (SEC-RTE-02).
const CLIENT_CONTEXT_ELEMENTS: &[&str] = &[
    "actions",
    "always-actions",
    "pre-actions",
    "row-actions",
    "actions-extend",
];

/// Each `client-context` name that its actions element neither sets nor mentions: no attribute of an action in it starts
/// with the name (a `set` field, an `entity-find` list, a service call's out-map) and no script text names it. An
/// element whose actions may set any name (a `service-call` with no `out-map` or `out-map="context"`, a `script` from a
/// location) is not checked.
fn scan_client_context(node: &MNode, file: &mut FileReport) {
    for child in node.child_iter() {
        if CLIENT_CONTEXT_ELEMENTS.contains(&child.name().as_str()) {
            if let Some(text) = child.attribute("client-context") {
                let mut said = Vec::new();
                let open = mentions(&child, &mut said);
                for name in moqui_core::screen::client_context_names(&text) {
                    let set = said.iter().any(|text| has_word(text, &name));
                    if !open && !set {
                        file.client_context_gaps.push((
                            child.line(),
                            format!(
                                "<{} client-context> names {name}, which these actions never set",
                                child.name()
                            ),
                        ));
                    }
                }
            }
        }
        scan_client_context(&child, file);
    }
}

/// The maps of screen paths the apps build their links from: a value is a path such as `//People/Person`, which only a
/// `screen` (or the default `transition`) url resolves.
const SCREEN_LINK_MAPS: &[&str] = &["sharedLinks", "appLinks", "linkBase"];

/// The elements whose `url` takes a `url-type`: the widgets and a transition's responses.
const URL_TYPED: &[&str] = &[
    "link",
    "image",
    "default-response",
    "conditional-response",
    "error-response",
];

/// `plain-screen-link` (BOSS PPL-UI-001): each `link`, `image` and transition response with `url-type="plain"` whose
/// `url` is decidably a screen path: a literal `//Name` (the first name holds no `.` or `:` and is not `localhost`, so not
/// a protocol-relative host), or a `${}` expression that reads one of [`SCREEN_LINK_MAPS`]. A plain url is written as it
/// is, and the browser takes `//People/Person` for the host `People` (a response redirects there).
fn scan_plain_screen_links(node: &MNode, file: &mut FileReport) {
    for child in node.child_iter() {
        let name = child.name();
        if URL_TYPED.contains(&name.as_str()) && child.attribute("url-type").as_deref() == Some("plain") {
            let url = child.attribute("url").unwrap_or_default();
            let literal = url.strip_prefix("//").and_then(|rest| {
                let first = rest.split(['/', '?', '#']).next().unwrap_or("");
                let screen = !first.is_empty()
                    && !first.contains(['.', ':', '$'])
                    && !first.eq_ignore_ascii_case("localhost")
                    && first.starts_with(|ch: char| ch.is_ascii_alphabetic());
                screen.then(|| format!("<{name}> url {url} is a screen path"))
            });
            let mapped = || {
                url.contains("${")
                    .then(|| SCREEN_LINK_MAPS.iter().find(|map| has_word(&url, map)))
                    .flatten()
                    .map(|map| format!("<{name}> url {url} reads {map}, whose values are screen paths"))
            };
            if let Some(detail) = literal.or_else(mapped) {
                file.plain_screen_links.push((
                    child.line(),
                    format!(
                        "{detail}: with url-type=\"plain\" the browser reads //Name as a host; use url-type=\"screen\" \
                         (or none)"
                    ),
                ));
            }
        }
        scan_plain_screen_links(&child, file);
    }
}

/// The verbs of a service that writes by its name (Big-Reviews1 A2-4).
const WRITING_VERBS: &[&str] = &["create", "update", "store", "delete", "send"];

/// The verb of a service name: `a.b.Services.create#Thing` and `create#a.b.Thing` are `create`.
fn service_verb(name: &str) -> &str {
    let head = name.split_once('#').map_or(name, |(head, _)| head);
    head.rsplit('.').next().unwrap_or(head)
}

/// [`FileReport::transition_reads`]: a read-only transition (`read-only="true"`, or `method="get"`, which implies it)
/// whose single service (its `service-call`, or the one `service-call` of its actions) writes by its verb; and an
/// `anchor` or `anchor-button` link whose url is a transition of this file with actions that is not read-only.
fn scan_transition_reads(root: &MNode, file: &mut FileReport) {
    let mut writes = BTreeSet::new();
    for transition in root.children_named("transition") {
        let name = transition.attribute("name").unwrap_or_default();
        let mut calls = Vec::new();
        collect_named(&transition, "service-call", &mut calls);
        let mut scripts = Vec::new();
        collect_named(&transition, "script", &mut scripts);
        let mut entity_writes = Vec::new();
        for element in ENTITY_WRITES {
            collect_named(&transition, element, &mut entity_writes);
        }
        let has_actions = !calls.is_empty() || transition.first_named("actions").is_some();
        let read_only = transition.attribute_is("read-only", "true")
            || transition
                .attribute("method")
                .is_some_and(|method| method.eq_ignore_ascii_case("get"));
        if has_actions && !read_only {
            writes.insert(name.to_string());
        }
        if !read_only {
            continue;
        }
        // the services it calls: its service-call elements and the literal names of its scripts' service calls (a name
        // built at run time is not resolved)
        let mut services: Vec<String> = calls
            .iter()
            .map(|call| call.attribute("name").unwrap_or_default())
            .collect();
        for script in &scripts {
            let text = script.text().unwrap_or_default();
            services.extend(SCRIPT_SERVICE.captures_iter(&text).map(|found| found[1].to_string()));
        }
        // an entity write always writes; a service by its verb, when it is the transition's only one
        let write = entity_writes
            .first()
            .map(|element| {
                let entity = element
                    .attribute("value-field")
                    .or_else(|| element.attribute("entity-name"))
                    .unwrap_or_default();
                format!("its {} {entity}", element.name())
            })
            .or_else(|| match services.as_slice() {
                [service] if WRITING_VERBS.contains(&service_verb(service)) => Some(format!("its service {service}")),
                _ => None,
            });
        if let Some(write) = write {
            file.transition_reads.push((
                transition.line(),
                format!(
                    "transition {name} is read-only (read-only=\"true\" or method=\"get\") but {write} writes: a GET \
                     with its parameters on the URL, which a link or another site may start, runs it"
                ),
            ));
        }
    }
    if !writes.is_empty() {
        scan_write_anchors(root, &writes, file);
    }
}

/// A page key set by a script or a `set`: `slipRowsCount = ...`, `context.slipRowsPageMaxIndex = ...`, or the name as a
/// string (`ec.context.put('slipRowsCount', ...)`, `out['slipRowsCount']`).
static PAGE_KEY_SET: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r#"\b([A-Za-z_]\w*?)(Count|PageMaxIndex)(?:\s*=(?:[^=]|$)|['"])"#).expect("the page key pattern")
});

/// [`FileReport::page_keys`]: each `paginate="true"` form-list whose list (a plain name) has no `Count` or
/// `PageMaxIndex` the file sets, nor an `entity-find` of that list, which sets them, while the file sets another list's
/// `PageMaxIndex`. Only what the file says: a screen whose actions take a service's results onto the context
/// (`out-map="context"`) or run a script from a location is not read, and neither is a key built at run time
/// (`context[name + 'Count']`), which sets no other name either.
fn scan_page_keys(root: &MNode, file: &mut FileReport) {
    let mut lists = Vec::new();
    collect_named(root, "form-list", &mut lists);
    let paged: Vec<(u32, String, String)> = lists
        .iter()
        .filter(|list| list.attribute_is("paginate", "true"))
        .filter_map(|list| {
            let name = list.attribute("list")?;
            let plain = !name.is_empty() && name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
            plain.then(|| (list.line(), list.attribute("name").unwrap_or_default(), name))
        })
        .collect();
    if paged.is_empty() {
        return;
    }
    let mut texts = Vec::new();
    let mut found = BTreeSet::new();
    if !page_key_texts(root, false, &mut texts, &mut found) {
        return;
    }
    let mut counts = BTreeSet::new();
    let mut max_indexes = BTreeSet::new();
    for text in &texts {
        for set in PAGE_KEY_SET.captures_iter(text) {
            let (name, key) = (set[1].to_string(), &set[2]);
            if key == "Count" {
                counts.insert(name);
            } else {
                max_indexes.insert(name);
            }
        }
    }
    for (line, form, list) in paged {
        if found.contains(&list) || counts.contains(&list) || max_indexes.contains(&list) {
            continue;
        }
        let Some(other) = max_indexes.iter().next() else {
            continue;
        };
        file.page_keys.push((
            line,
            format!(
                "form-list {form} pages list {list}, but the screen sets the page keys of {other} ({other}PageMaxIndex), \
                 not {list}Count or {list}PageMaxIndex: the page bar reads the list's own, so it is not drawn and the \
                 rows past the first page cannot be reached; name the keys for the list shown"
            ),
        ));
    }
}

/// The attribute values and texts of the elements under `node` into `texts`, a `set` element's field as an
/// assignment, and the lists an `entity-find` makes into `found`; false when a service's results go onto the context
/// outside a transition or a script runs from a location, so what the file sets is not known.
fn page_key_texts(node: &MNode, in_transition: bool, texts: &mut Vec<String>, found: &mut BTreeSet<String>) -> bool {
    for child in node.child_iter() {
        let name = child.name();
        let in_transition = in_transition || name == "transition";
        if !in_transition
            && ((name == "service-call" && child.attribute_is("out-map", "context"))
                || (name == "script" && child.attribute("location").is_some_and(|location| !location.is_empty())))
        {
            return false;
        }
        if name == "entity-find" {
            if let Some(list) = child.attribute("list") {
                found.insert(list);
            }
        }
        if name == "set" {
            if let Some(field) = child.attribute("field") {
                texts.push(format!("{field} = set"));
            }
        }
        for (_, value) in child.attributes() {
            texts.push(value);
        }
        if let Some(text) = child.text() {
            texts.push(text);
        }
        if !page_key_texts(&child, in_transition, texts, found) {
            return false;
        }
    }
    true
}

/// The action elements that write an entity row.
const ENTITY_WRITES: [&str; 4] = [
    "entity-create",
    "entity-update",
    "entity-delete",
    "entity-delete-by-condition",
];

/// A script's service call with a literal name: `ec.service.sync().name("a.b.Services.update#Thing")`.
static SCRIPT_SERVICE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r#"service\s*\.\s*(?:sync|async)\(\s*\)\s*\.\s*name\(\s*['"]([\w.#]+)['"]\s*\)"#)
        .expect("the script service pattern")
});

/// Each `link` under `node` of link-type `anchor` or `anchor-button` to one of `writes`, this file's transitions with
/// actions that are not read-only.
fn scan_write_anchors(node: &MNode, writes: &BTreeSet<String>, file: &mut FileReport) {
    for child in node.child_iter() {
        if child.has_name("link") {
            let link_type = child.attribute("link-type").unwrap_or_default();
            let url = child.attribute("url").unwrap_or_default();
            let url_type = child.attribute("url-type").unwrap_or_default();
            if matches!(link_type.as_str(), "anchor" | "anchor-button")
                && matches!(url_type.as_str(), "" | "transition")
                && writes.contains(url.as_str())
            {
                file.transition_reads.push((
                    child.line(),
                    format!(
                        "<link url=\"{url}\" link-type=\"{link_type}\"> is a GET to a transition with actions that is not \
                         read-only, which the server refuses with URL parameters: use link-type=\"hidden-form-link\" (a \
                         POST), or mark the transition read-only if it only reads"
                    ),
                ));
            }
        }
        scan_write_anchors(&child, writes, file);
    }
}

/// The elements named `name` under `node`, at any depth.
fn collect_named(node: &MNode, name: &str, out: &mut Vec<MNode>) {
    for child in node.child_iter() {
        if child.has_name(name) {
            out.push(child.clone());
        }
        collect_named(&child, name, out);
    }
}

/// The attribute values and text of the actions under `node` into `out`; true when one of them may set any name.
fn mentions(node: &MNode, out: &mut Vec<String>) -> bool {
    let mut open = false;
    for child in node.child_iter() {
        let name = child.name();
        let out_map = child.attribute("out-map").unwrap_or_default();
        if (name == "service-call" && (out_map.is_empty() || out_map == "context"))
            || (name == "script" && child.attribute("location").is_some_and(|location| !location.is_empty()))
        {
            open = true;
        }
        for (_, value) in child.attributes() {
            out.push(value);
        }
        if let Some(text) = child.text() {
            out.push(text);
        }
        open |= mentions(&child, out);
    }
    open
}

/// Whether `text` holds `word` with no identifier character on either side.
fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let before = text.get(..at).and_then(|head| head.chars().next_back());
        let after = text.get(at + word.len()..).and_then(|tail| tail.chars().next());
        let ident = |ch: Option<char>| ch.is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$');
        !ident(before) && !ident(after)
    })
}

/// The containers and sections of a screen with no name or id to anchor a `screen-extend` to.
fn scan_anchors(node: &MNode, file: &mut FileReport) {
    for child in node.child_iter() {
        let name = child.name();
        if matches!(
            name.as_str(),
            "container" | "container-box" | "container-row" | "section" | "section-iterate"
        ) && !child.has_attribute("name")
            && !child.has_attribute("id")
        {
            file.unnamed_anchors.push((child.line(), name));
        }
        scan_anchors(&child, file);
    }
}

/// The render modes a screen allows, as `allows_render_mode` reads them: none set, or `all`, is every mode.
fn screen_allows(screen: &MNode, mode: &str) -> bool {
    let modes = screen.attribute("render-modes").unwrap_or_default();
    modes.trim().is_empty()
        || modes
            .split(',')
            .any(|name| matches!(name.trim(), "all") || name.trim() == mode)
}

fn text_types(text: &MNode) -> Vec<String> {
    text.attribute("type")
        .unwrap_or_default()
        .split(',')
        .map(|kind| kind.trim().to_string())
        .filter(|kind| !kind.is_empty())
        .collect()
}

/// The two tui findings of plans/archive/Screen-TUI-Impl.md 2.9.
fn scan_tui(screen: &MNode, file: &mut FileReport) {
    let modes = screen.attribute("render-modes").unwrap_or_default();
    let named: Vec<&str> = modes.split(',').map(str::trim).collect();
    if named.contains(&"qvue") && !named.contains(&"tui") && !named.contains(&"all") {
        file.tui_missing
            .push((screen.line(), format!("render-modes \"{modes}\" has qvue and no tui")));
    }
    let renders_tui = screen_allows(screen, "tui");
    let mut stack = vec![screen.clone()];
    while let Some(node) = stack.pop() {
        if node.has_name("render-mode") {
            let texts = node.children_named("text");
            let has_tui = texts
                .iter()
                .any(|text| text_types(text).iter().any(|kind| kind == "tui"));
            let browser = texts
                .iter()
                .find(|text| text_types(text).iter().any(|kind| kind == "qvt" || kind == "qvue"));
            if let (true, false, Some(text)) = (renders_tui, has_tui, browser) {
                file.tui_missing.push((
                    text.line(),
                    format!(
                        "render-mode text type \"{}\" has no tui text",
                        text_types(text).join(",")
                    ),
                ));
            }
        }
        if node.has_name("text") && text_types(&node).iter().any(|kind| kind == "tui") {
            let body = node.text().unwrap_or_default();
            if !node.attribute_is("template", "false") && has_bare_expansion(&body) {
                file.tui_unsafe.push(node.line());
            }
        }
        stack.extend(node.children().into_iter().rev());
    }
}

/// A `${...}` whose expression is not a `JSON.stringify(...)` call. A `${` inside an expression (a template literal
/// in the `JSON.stringify` call, a string, a comment) is part of that expression, not one of the text's.
fn has_bare_expansion(body: &str) -> bool {
    let mut index = 0;
    while let Some(at) = body[index..].find("${") {
        let start = index + at + 2;
        if !body[start..].trim_start().starts_with("JSON.stringify(") {
            return true;
        }
        match moqui_core::script::template::interpolation_end(body, start) {
            Some(end) => index = end + 1,
            None => return false,
        }
    }
    false
}

/// Root elements a Groovy lint scans: screens and forms, services, ECA rules, and data files.
const GROOVY_ROOTS: &[&str] = &[
    "screen",
    "forms",
    "widget-template",
    "widget-templates",
    "services",
    "secas",
    "eecas",
    "emecas",
    "gitecas",
    "entity-facade-xml",
    "seed-data",
];

/// Scans a parsed file with the same walk the lints use, for the tests of the hazard rules.
#[cfg(test)]
pub(crate) fn scan_for_tests(root: &MNode, file: &mut FileReport) {
    scan_node(root, false, file);
}

/// `moqui lint --groovy`: the pre-scan of a component tree that has not been migrated, such as mantle. Every XML
/// file under the roots whose root element is a screen, form, service, ECA or data file is scanned as the screen lint
/// scans a screen, and the `.groovy` files are listed. Nothing fails: the report is what is left to convert.
///
/// # Errors
///
/// Returns an error when a directory cannot be read.
pub fn lint_groovy(roots: &[PathBuf], show_all: bool) -> Result<ScreenLintReport, Error> {
    let (mut paths, mut groovy) = collect_all(roots)?;
    paths.sort();
    groovy.sort();
    let mut report = ScreenLintReport {
        title: "Groovy idiom lint",
        groovy_files: groovy,
        show_all,
        ..ScreenLintReport::default()
    };
    for path in paths {
        let text = std::fs::read_to_string(&path).map_err(|err| Error::new(format!("{}: {err}", path.display())))?;
        let root = match MNode::parse_text(&path.display().to_string(), &text) {
            Ok(root) => root,
            Err(err) => {
                report.unparsed.push((path, err.to_string()));
                continue;
            }
        };
        if !GROOVY_ROOTS.contains(&root.name().as_str()) {
            continue;
        }
        let mut file = FileReport {
            path,
            ..FileReport::default()
        };
        scan_node(&root, false, &mut file);
        crate::lint_hazards::refine(&root, &mut file);
        report.files.push(file);
    }
    Ok(report)
}

/// Every `.xml` file under `roots`, then every `.groovy` one, skipping hidden directories and build output.
pub(crate) fn collect_all(roots: &[PathBuf]) -> Result<(Vec<PathBuf>, Vec<PathBuf>), Error> {
    let enters = |name: &str| !name.starts_with('.') && !["build", "target", "node_modules"].contains(&name);
    let takes = |path: &Path| {
        let hidden = path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'));
        !hidden && (has_extension(path, "xml") || has_extension(path, "groovy"))
    };
    let files = crate::walk::project_files(roots, &enters, &takes)?;
    Ok(files.into_iter().partition(|path| has_extension(path, "xml")))
}

/// The XML files under `roots` the screen lint reads: those in their `screen`, `template` and `screen-extend`
/// directories, and a root that is a file.
pub(crate) fn collect_screen_files(roots: &[PathBuf]) -> Result<Vec<PathBuf>, Error> {
    let takes = |path: &Path| {
        has_extension(path, "xml")
            && (path.parent().is_some_and(path_in_screen_dirs) || roots.iter().any(|root| root == path))
    };
    Ok(crate::walk::project_files(roots, &|_| true, &takes)?)
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|ext| ext == extension)
}

/// The directories whose XML files are screens, templates of screen parts, or screen extensions.
const SCREEN_DIRS: &[&str] = &["screen", "template", "screen-extend"];

fn path_has_screen(path: &Path) -> bool {
    path.components().any(|part| part.as_os_str() == "screen")
}

/// A file of screen parts under a `template` directory (not under a `screen` one): included into screens.
fn is_template(path: &Path) -> bool {
    !path_has_screen(path) && path.components().any(|part| part.as_os_str() == "template")
}

fn path_in_screen_dirs(path: &Path) -> bool {
    path.components()
        .any(|part| SCREEN_DIRS.iter().any(|dir| part.as_os_str() == *dir))
}

fn scan_node(node: &MNode, in_actions: bool, file: &mut FileReport) {
    let name = node.name();
    let action_root = ACTION_CONTAINERS.contains(&name.as_str()) || LOOSE_ACTIONS.contains(&name.as_str());
    if !in_actions {
        if action_root {
            check_generated(node, file);
        } else if name == "condition" {
            check_condition(node, file);
        }
    }
    scan_attributes(node, &name, file);
    scan_body(node, &name, file);
    for child in node.child_iter() {
        scan_node(&child, in_actions || action_root || name == "condition", file);
    }
}

/// The elements of each `widgets`, `fail-widgets` and `widget-template` that the html macros do not name, walked as the
/// generator walks them: a subtree a macro reads for itself (`opaque`) is not looked into, and its own `widgets` are
/// found on their own.
fn scan_widgets(node: &MNode, names: &HashSet<String>, opaque: &HashSet<String>, file: &mut FileReport) {
    fn walk(node: &MNode, names: &HashSet<String>, opaque: &HashSet<String>, file: &mut FileReport) {
        for child in node.child_iter() {
            let name = child.name();
            // form assembly replaces it with the template's widgets before anything is generated
            if name == "widget-template-include" {
                continue;
            }
            if !names.contains(&name) {
                file.unknown_elements.push((child.line(), name));
            } else if !opaque.contains(&name) {
                walk(&child, names, opaque, file);
            }
        }
    }
    if matches!(
        &*node.name_rc(),
        "widgets" | "fail-widgets" | "widget-template" | "widgets-extend"
    ) {
        walk(node, names, opaque, file);
    }
    for child in node.child_iter() {
        scan_widgets(&child, names, opaque, file);
    }
}

fn check_generated(node: &MNode, file: &mut FileReport) {
    if out_of_time(node, file) {
        return;
    }
    let xml = actions_xml(node);
    if let Some(why) = untrusted_actions(node, &xml, file) {
        let mut worst = (node.clone(), why);
        // a large block is named whole: each narrowing check generates and parses its subtree again
        if xml.len() <= NARROW_MAX_BYTES {
            narrow(node, &mut worst, file);
        }
        file.generated_errors
            .push((worst.0.line(), format!("{} {}", worst.0.name(), worst.1)));
    }
}

/// How many descendants [`narrow`] checks at most in a file: each check generates and parses its subtree again, so a
/// block nested deep around a large script would otherwise be read once for each level, and a file of many blocks once
/// for each block.
const NARROW_CHECKS: usize = 32;

/// The largest block [`narrow`] looks into; a larger one is named whole.
const NARROW_MAX_BYTES: usize = 64 * 1024;

/// About how much XML [`narrow`] checks again in all in a file.
const NARROW_BYTES: usize = 256 * 1024;

/// The deepest descendant that fails by itself, so the report names an element and not a whole block; within the
/// file's narrowing budget, and only while each check runs: one not run (too large, busy) ends it, the deepest found by
/// then named.
fn narrow(node: &MNode, worst: &mut (MNode, String), file: &mut FileReport) {
    let mut current = node.clone();
    'down: loop {
        let children: Vec<MNode> = current.child_iter().collect();
        for child in children {
            if file.budget.narrow_checks == 0 || file.budget.narrow_bytes == 0 || out_of_time(&child, file) {
                return;
            }
            let xml = actions_xml(&child);
            file.budget.narrow_checks -= 1;
            file.budget.narrow_bytes = file.budget.narrow_bytes.saturating_sub(xml.len());
            match untrusted::check_actions(&xml) {
                untrusted::Bounded::Done(Err(err)) => {
                    *worst = (child.clone(), err.to_string());
                    current = child;
                    continue 'down;
                }
                untrusted::Bounded::Done(Ok(())) => {}
                _ => return,
            }
        }
        return;
    }
}

/// The generated script of `xml` (of `node`) checked as untrusted text: its error, if any. One too large to check, or
/// whose check could not run, is noted as unchecked on the file, not an error.
fn untrusted_actions(node: &MNode, xml: &str, file: &mut FileReport) -> Option<String> {
    let checked = untrusted::check_actions(xml);
    if let Some(why) = checked.unchecked() {
        file.unchecked.push((node.line(), format!("{} {why}", node.name())));
        return None;
    }
    checked.done().and_then(Result::err).map(|err| err.to_string())
}

/// The `actions` XML of an action block or a loose action, as the generator reads it.
fn actions_xml(node: &MNode) -> String {
    let name = node.name();
    let copy = node.deep_copy();
    if ACTION_CONTAINERS.contains(&name.as_str()) {
        copy.set_name("actions");
        copy.write_string()
    } else {
        // The form widgets run an `entity-find` with no `list`. The generator wants a name.
        if name == "entity-find" && !copy.has_attribute("list") {
            copy.set_attribute("list", "_formList");
        }
        format!("<actions>{}</actions>", copy.write_string())
    }
}

fn check_condition(node: &MNode, file: &mut FileReport) {
    if out_of_time(node, file) {
        return;
    }
    let xml = format!("<actions><if>{}</if></actions>", node.deep_copy().write_string());
    if let Some(err) = untrusted_actions(node, &xml, file) {
        file.generated_errors.push((node.line(), format!("condition {err}")));
    }
}

pub(crate) fn is_expression_attr(element: &str, attr: &str) -> bool {
    match attr {
        // A report-embed's from is a time (now-7d), expanded as a string; its variables are the expression.
        "from" if element == "report-embed" => false,
        "variables" => element == "report-embed",
        "condition" | "from" | "in-map" | "parameter-map" | "text-map" => true,
        "list" => matches!(
            element,
            "section-iterate"
                | "iterate"
                | "form-list"
                | "tree-sub-node"
                | "list-options"
                | "order-map-list"
                | "filter-map-list"
        ),
        "map" => element == "form-single",
        _ => false,
    }
}

fn scan_attributes(node: &MNode, element: &str, file: &mut FileReport) {
    let line = node.line();
    for (attr, value) in node.attributes() {
        if value.trim().is_empty() || attr.contains(':') {
            continue;
        }
        if is_expression_attr(element, &attr) {
            file.sites
                .push(site(line, element, &attr, SiteKind::Expression, &value, true));
            continue;
        }
        let text = value.as_str();
        for embedded in embedded_expressions(text) {
            file.sites
                .push(site(line, element, &attr, SiteKind::Template, &embedded, false));
        }
        if let Some(at) = dollar_name(text) {
            let mut found = site(line, element, &attr, SiteKind::Template, text, false);
            // The text around a `$name` is not an expression, so it is not parsed: the idiom is the finding.
            found.error = None;
            found
                .idioms
                .push((Idiom::GStringDollarName, text[at..].chars().take(24).collect()));
            file.sites.push(found);
        }
    }
}

fn scan_body(node: &MNode, element: &str, file: &mut FileReport) {
    let line = node.line();
    if element == "text" {
        scan_text(node, line, file);
        return;
    }
    let Some(body) = node.text().filter(|text| !text.trim().is_empty()) else {
        return;
    };
    match element {
        "script" | "expression" => file
            .sites
            .push(site(line, element, "text", SiteKind::Script, &body, true)),
        "message" | "log" => {
            for embedded in embedded_expressions(&body) {
                file.sites
                    .push(site(line, element, "text", SiteKind::Template, &embedded, false));
            }
        }
        _ => {}
    }
}

/// Text types of render modes that were dropped. Their bodies are never rendered.
const DROPPED_TEXT_TYPES: &[&str] = &["vuet", "vue", "js"];

/// A `<text>` body with `template` not `false` is a fancy template and is compiled here. A `.ftl`
/// location is listed.
fn scan_text(node: &MNode, line: u32, file: &mut FileReport) {
    let kinds = node.attribute("type").unwrap_or_default();
    let dropped = !kinds.is_empty() && kinds.split(',').all(|kind| DROPPED_TEXT_TYPES.contains(&kind.trim()));
    if let Some(location) = node.attribute("location").filter(|location| location.contains(".ftl")) {
        file.ftl.push(FtlRef {
            line,
            element: "text".to_string(),
            detail: format!("location {location}"),
        });
    }
    let Some(body) = node.text().filter(|text| !text.trim().is_empty()) else {
        return;
    };
    if node.attribute_is("template", "false") || dropped {
        return;
    }
    match moqui_core::script::template::check_template(&body) {
        Ok(()) => file.dialect_bodies += 1,
        Err(err) => file
            .template_errors
            .push((line, format!("text body: {}", err.message()))),
    }
}

fn site(line: u32, element: &str, attr: &str, kind: SiteKind, text: &str, whole: bool) -> Site {
    // untrusted text (a file being checked, a model's proposal): an attribute read up to a template expression's
    // length, a script body up to a file's, each on a stack sized to it
    let cap = if kind == SiteKind::Script {
        untrusted::MAX_CHECKED
    } else {
        untrusted::MAX_ATTRIBUTE
    };
    let checked = untrusted::js_error(text, cap);
    let unchecked = checked.unchecked();
    let error = checked.done().flatten().map(|err| err.to_string());
    let mut idioms = classify(text);
    if whole && kind == SiteKind::Expression {
        if let Some(sample) = truthiness_candidate(attr, text) {
            idioms.push((Idiom::EmptyCollectionTruthiness, sample));
        }
    }
    Site {
        line,
        element: element.to_string(),
        attribute: attr.to_string(),
        kind,
        text: text.to_string(),
        error,
        unchecked,
        idioms,
    }
}

/// The text of each `${...}` in `text`, with nested braces and strings respected.
pub(crate) fn embedded_expressions(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index + 1 < bytes.len() {
        if bytes[index] == b'$' && bytes[index + 1] == b'{' && (index == 0 || bytes[index - 1] != b'\\') {
            let start = index + 2;
            let mut depth = 1;
            let mut quote = 0u8;
            let mut end = start;
            while end < bytes.len() {
                let byte = bytes[end];
                if quote != 0 {
                    if byte == b'\\' {
                        end += 1;
                    } else if byte == quote {
                        quote = 0;
                    }
                } else if byte == b'\'' || byte == b'"' {
                    quote = byte;
                } else if byte == b'{' {
                    depth += 1;
                } else if byte == b'}' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                end += 1;
            }
            if end > bytes.len() {
                end = bytes.len();
            }
            out.push(text[start..end].to_string());
            index = end;
        }
        index += 1;
    }
    out
}

/// Position of a `$name` interpolation, which Groovy expands and a JS template literal does not.
fn dollar_name(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    (0..bytes.len().saturating_sub(1)).find(|&index| {
        bytes[index] == b'$'
            && (bytes[index + 1].is_ascii_alphabetic() || bytes[index + 1] == b'_')
            && (index == 0 || bytes[index - 1] != b'\\')
    })
}

/// A bare condition on a name that reads like a collection. Groovy tests it for empty. JavaScript does not.
fn truthiness_candidate(attr: &str, text: &str) -> Option<String> {
    if attr != "condition" {
        return None;
    }
    const SUFFIXES: &[&str] = &[
        "List", "Map", "Set", "Rows", "Values", "Options", "Ids", "Items", "Entries",
    ];
    let masked = mask_strings(text);
    if masked.contains(".length") || masked.contains("Object.keys") {
        return None;
    }
    for operand in masked.split(['&', '|']) {
        let operand = operand.trim().trim_start_matches('!').trim();
        let operand = operand.trim_start_matches('(').trim_end_matches(')').trim();
        if operand.is_empty()
            || !operand
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        {
            continue;
        }
        let last = operand.rsplit('.').next().unwrap_or(operand);
        if SUFFIXES.iter().any(|suffix| last.ends_with(suffix)) || last.ends_with("list") || last == "list" {
            return Some(operand.to_string());
        }
    }
    None
}

/// Replace the characters inside string literals, template literals and comments with spaces, keeping the quotes and
/// newlines. The code inside a template literal's `${..}` is kept. A space stands for each byte, so offsets in the
/// result are offsets in `text`.
pub(crate) fn mask_strings(text: &str) -> String {
    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Code,
        Quote(char),
        Template,
        Line,
        Block,
    }
    fn blank(out: &mut String, ch: char) {
        for _ in 0..ch.len_utf8() {
            out.push(' ');
        }
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut mode = Mode::Code;
    let mut escaped = false;
    // Brace depth inside each open `${`; the last entry is the innermost one.
    let mut braces: Vec<usize> = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        let next = chars.get(index + 1).copied();
        match mode {
            Mode::Quote(open) => {
                if escaped {
                    escaped = false;
                    blank(&mut out, ch);
                } else if ch == '\\' {
                    escaped = true;
                    blank(&mut out, ch);
                } else if ch == open {
                    mode = Mode::Code;
                    out.push(ch);
                } else {
                    blank(&mut out, ch);
                }
            }
            Mode::Template => {
                if escaped {
                    escaped = false;
                    blank(&mut out, ch);
                } else if ch == '\\' {
                    escaped = true;
                    blank(&mut out, ch);
                } else if ch == '`' {
                    mode = Mode::Code;
                    out.push(ch);
                } else if ch == '$' && next == Some('{') {
                    out.push_str("${");
                    braces.push(0);
                    mode = Mode::Code;
                    index += 1;
                } else {
                    blank(&mut out, ch);
                }
            }
            Mode::Line => {
                if ch == '\n' {
                    mode = Mode::Code;
                    out.push(ch);
                } else {
                    blank(&mut out, ch);
                }
            }
            Mode::Block => {
                if ch == '*' && next == Some('/') {
                    mode = Mode::Code;
                    out.push_str("  ");
                    index += 1;
                } else if ch == '\n' {
                    out.push(ch);
                } else {
                    blank(&mut out, ch);
                }
            }
            Mode::Code => match ch {
                '\'' | '"' => {
                    mode = Mode::Quote(ch);
                    out.push(ch);
                }
                '`' => {
                    mode = Mode::Template;
                    out.push(ch);
                }
                '/' if next == Some('/') => {
                    mode = Mode::Line;
                    out.push_str("  ");
                    index += 1;
                }
                '/' if next == Some('*') => {
                    mode = Mode::Block;
                    out.push_str("  ");
                    index += 1;
                }
                '{' => {
                    if let Some(depth) = braces.last_mut() {
                        *depth += 1;
                    }
                    out.push(ch);
                }
                '}' => {
                    match braces.last_mut() {
                        Some(0) => {
                            braces.pop();
                            mode = Mode::Template;
                        }
                        Some(depth) => *depth -= 1,
                        None => {}
                    }
                    out.push(ch);
                }
                _ => out.push(ch),
            },
        }
        index += 1;
    }
    out
}

/// Words after which a `/` starts a regular expression, as an operand comes next (`return /x/.test(a)`).
const OPERAND_KEYWORDS: [&str; 13] = [
    "return",
    "typeof",
    "instanceof",
    "in",
    "of",
    "new",
    "delete",
    "void",
    "throw",
    "case",
    "do",
    "else",
    "yield",
];

/// Whether the script has a double-quoted string with a `${` or a `$name` in it (a Groovy GString). `//` and `/* */`
/// comments and regular expression literals are skipped, so an apostrophe in a comment or a quote in a pattern opens no
/// string. A `/` starts a regular expression where an operand may come (at the start, after an operator, an opening
/// bracket or a keyword such as `return`) and divides after a name, a number, a string or a closing bracket.
fn has_gstring(text: &str) -> bool {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut index = 0;
    let mut operand_next = true;
    while index < len {
        let byte = bytes[index];
        let next = bytes.get(index + 1).copied();
        if byte == b'/' && next == Some(b'/') {
            while index < len && bytes[index] != b'\n' {
                index += 1;
            }
        } else if byte == b'/' && next == Some(b'*') {
            index = text[index + 2..].find("*/").map_or(len, |at| index + 2 + at + 2);
        } else if byte == b'/' && operand_next {
            // a regular expression literal: to its closing `/` outside a character class, then its flags
            index += 1;
            let mut class = false;
            while index < len && bytes[index] != b'\n' {
                match bytes[index] {
                    b'\\' => index += 1,
                    b'[' => class = true,
                    b']' => class = false,
                    b'/' if !class => break,
                    _ => {}
                }
                index += 1;
            }
            index += 1;
            while index < len && is_ident(bytes[index]) {
                index += 1;
            }
            operand_next = false;
        } else if byte == b'"' || byte == b'\'' || byte == b'`' {
            let mut end = index + 1;
            while end < len && bytes[end] != byte {
                if bytes[end] == b'\\' {
                    end += 1;
                }
                end += 1;
            }
            let end = end.min(len);
            if byte == b'"' {
                let inner = &text[index + 1..end];
                if inner.contains("${") || dollar_name(inner).is_some() {
                    return true;
                }
            }
            index = end + 1;
            operand_next = false;
        } else if is_ident(byte) {
            let start = index;
            while index < len && is_ident(bytes[index]) {
                index += 1;
            }
            let property = text[..start].trim_end().ends_with('.');
            operand_next = !property && OPERAND_KEYWORDS.contains(&&text[start..index]);
        } else if byte.is_ascii_whitespace() {
            index += 1;
        } else {
            operand_next = !matches!(byte, b')' | b']' | b'}');
            index += 1;
        }
    }
    false
}

fn word_at(bytes: &[u8], at: usize, len: usize) -> bool {
    let before = at == 0 || !is_ident(bytes[at - 1]);
    let after = at + len >= bytes.len() || !is_ident(bytes[at + len]);
    before && after
}

fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

fn find_words(masked: &str, word: &str) -> Vec<usize> {
    let bytes = masked.as_bytes();
    masked
        .match_indices(word)
        .map(|(at, _)| at)
        .filter(|&at| word_at(bytes, at, word.len()))
        .collect()
}

pub(crate) fn snippet(text: &str, at: usize) -> String {
    let start = text.floor_char_boundary(at.saturating_sub(8));
    let end = text.ceil_char_boundary((at + 24).min(text.len()));
    text[start..end].to_string()
}

/// The Groovy idioms in one expression or script, each with a short sample.
pub fn classify(text: &str) -> Vec<(Idiom, String)> {
    let masked = mask_strings(text);
    let m = masked.as_str();
    let bytes = m.as_bytes();
    let mut out: Vec<(Idiom, String)> = Vec::new();

    if let Some(at) = m.find("?:") {
        out.push(sample(text, Idiom::Elvis, at));
    }
    if let Some(at) = m.find("?.") {
        out.push(sample(text, Idiom::SafeNavigation, at));
    }
    if let Some(at) = range_at(bytes) {
        out.push(sample(text, Idiom::Range, at));
    }
    if moqui_core::script::parse::has_closure_call(m) || moqui_core::script::parse::has_groovy_arrow(m) {
        out.push(sample(
            text,
            Idiom::Closure,
            m.find("->").or_else(|| m.find('{')).unwrap_or(0),
        ));
    }
    if has_gstring(text) {
        out.push(sample(text, Idiom::GString, text.find('"').unwrap_or(0)));
    }
    if let Some(at) = m.find("=~").or_else(|| m.find("~/")) {
        out.push(sample(text, Idiom::RegexOperator, at));
    }
    if let Some(at) = decimal_literal(bytes, true) {
        out.push(sample(text, Idiom::DecimalLiteral, at));
    }
    if let Some(at) = decimal_literal(bytes, false) {
        out.push(sample(text, Idiom::DecimalPointLiteral, at));
    }
    for word in ["BigDecimal", "toBigDecimal", "BigInteger"] {
        if let Some(&at) = find_words(m, word).first() {
            out.push(sample(text, Idiom::BigDecimal, at));
            break;
        }
    }
    if let Some(&at) = find_words(m, "setScale").first() {
        out.push(sample(text, Idiom::SetScale, at));
    }
    for at in find_words(m, "new") {
        let rest = m[at + 3..].trim_start();
        if rest.chars().next().is_some_and(char::is_uppercase) {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.')
                .collect();
            let idiom = if JS_GLOBALS.contains(&name.as_str()) {
                Idiom::NewJsType
            } else {
                Idiom::NewType
            };
            out.push((idiom, name));
        }
    }
    if let Some(at) = context_plus(m) {
        out.push(sample(text, Idiom::ContextPlus, at));
    }
    if let Some(at) = map_literal(bytes) {
        out.push(sample(text, Idiom::MapLiteral, at));
    }
    if let Some(at) = m.find("*.") {
        out.push(sample(text, Idiom::ListStar, at));
    }
    for at in find_words(m, "as") {
        if m[at + 2..].trim_start().chars().next().is_some_and(char::is_alphabetic) && at > 0 {
            out.push(sample(text, Idiom::AsCast, at));
            break;
        }
    }
    for at in find_words(m, "in") {
        if m[at + 2..].trim_start().starts_with('[') {
            out.push(sample(text, Idiom::InOperator, at));
            break;
        }
    }
    if let Some(&at) = find_words(m, "def").first() {
        out.push(sample(text, Idiom::Def, at));
    }
    if let Some(&at) = find_words(m, "catch").first() {
        let idiom = if typed_catch(&m[at + "catch".len()..]) {
            Idiom::Catch
        } else {
            Idiom::CatchBare
        };
        out.push(sample(text, idiom, at));
    }
    for (class, at) in static_calls(m) {
        if JS_GLOBALS.contains(&class.as_str()) {
            continue;
        }
        let idiom = if HOST_STATICS.contains(&class.as_str()) {
            Idiom::HostStatic
        } else {
            Idiom::StaticClass
        };
        out.push((idiom, format!("{class} {}", snippet(text, at))));
    }
    if let Some(at) = qualified_class(m) {
        out.push(sample(text, Idiom::StaticClass, at));
    }
    if m.contains(".'") || m.contains(".\"") {
        out.push(sample(
            text,
            Idiom::QuotedProperty,
            m.find(".'").or_else(|| m.find(".\"")).unwrap_or(0),
        ));
    }
    for method in COLLECTION_METHODS {
        if let Some(at) = m.find(method) {
            out.push(sample(text, Idiom::CollectionMethod, at));
            break;
        }
    }
    for method in ADD_METHODS {
        if let Some(at) = m.find(method) {
            out.push(sample(text, Idiom::AddCall, at));
            break;
        }
    }
    out
}

/// `catch (Exception e)` or `catch (A | B e)`: the text after `catch` opens with a typed parameter.
fn typed_catch(rest: &str) -> bool {
    let Some(inner) = rest.trim_start().strip_prefix('(') else {
        return false;
    };
    let inner = inner.split(')').next().unwrap_or("");
    inner.split_whitespace().count() > 1 || inner.contains('|')
}

fn sample(text: &str, idiom: Idiom, at: usize) -> (Idiom, String) {
    (idiom, snippet(text, at))
}

fn range_at(bytes: &[u8]) -> Option<usize> {
    (0..bytes.len().saturating_sub(1)).find(|&index| {
        bytes[index] == b'.'
            && bytes[index + 1] == b'.'
            && (index == 0 || bytes[index - 1] != b'.')
            && (index + 2 >= bytes.len() || bytes[index + 2] != b'.')
    })
}

/// A `1.5` (`suffix` false) or a `10g` / `10G` (`suffix` true) number.
fn decimal_literal(bytes: &[u8], suffix: bool) -> Option<usize> {
    for index in 0..bytes.len() {
        if !bytes[index].is_ascii_digit() || (index > 0 && (is_ident(bytes[index - 1]) || bytes[index - 1] == b'.')) {
            continue;
        }
        let mut end = index;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if !suffix && end + 1 < bytes.len() && bytes[end] == b'.' && bytes[end + 1].is_ascii_digit() {
            return Some(index);
        }
        if suffix
            && end < bytes.len()
            && matches!(bytes[end], b'g' | b'G')
            && (end + 1 >= bytes.len() || !is_ident(bytes[end + 1]))
        {
            return Some(index);
        }
    }
    None
}

fn map_literal(bytes: &[u8]) -> Option<usize> {
    for index in 0..bytes.len() {
        if bytes[index] != b'[' {
            continue;
        }
        let mut depth = 0;
        let mut question = false;
        for (offset, &byte) in bytes[index + 1..].iter().enumerate() {
            match byte {
                b'[' | b'(' | b'{' => depth += 1,
                b')' | b'}' => depth -= 1,
                b']' if depth == 0 => break,
                b']' => depth -= 1,
                b',' if depth == 0 => break,
                b'?' if depth == 0 => question = true,
                b':' if depth == 0 => {
                    let next = bytes.get(index + 1 + offset + 1).copied();
                    if !question && next != Some(b':') {
                        return Some(index);
                    }
                    break;
                }
                _ => {}
            }
            if depth < 0 {
                break;
            }
        }
    }
    None
}

/// Groovy's `context + [name: value]`, a copy of the context with entries added.
fn context_plus(masked: &str) -> Option<usize> {
    find_words(masked, "context").into_iter().find(|&at| {
        let rest = masked[at + "context".len()..].trim_start();
        rest.strip_prefix('+')
            .is_some_and(|rest| rest.trim_start().starts_with('['))
    })
}

/// A Java class written with its package, such as `org.moqui.resource.ResourceReference.isTextFilename(..)`: the script
/// has no `org` or `java` name, so it fails at run time. Only the class name is a host global where there is one.
fn qualified_class(masked: &str) -> Option<usize> {
    const PACKAGES: &[&str] = &[
        "org.moqui.",
        "org.apache.",
        "java.lang.",
        "java.util.",
        "java.math.",
        "java.sql.",
        "java.io.",
        "java.text.",
        "java.time.",
        "groovy.",
    ];
    let bytes = masked.as_bytes();
    for package in PACKAGES {
        let mut from = 0;
        while let Some(found) = masked[from..].find(package) {
            let at = from + found;
            from = at + package.len();
            if at > 0 && (is_ident(bytes[at - 1]) || bytes[at - 1] == b'.') {
                continue;
            }
            // a capitalized class name follows the lower case package path
            let rest = &masked[at..];
            let path_end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
                .unwrap_or(rest.len());
            let has_class = rest[..path_end]
                .split('.')
                .any(|part| part.chars().next().is_some_and(|c| c.is_ascii_uppercase()));
            if has_class {
                return Some(at);
            }
        }
    }
    None
}

fn static_calls(masked: &str) -> Vec<(String, usize)> {
    let bytes = masked.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index].is_ascii_uppercase()
            && (index == 0 || (!is_ident(bytes[index - 1]) && bytes[index - 1] != b'.'))
        {
            let mut end = index;
            while end < bytes.len() && is_ident(bytes[end]) {
                end += 1;
            }
            if end < bytes.len() && bytes[end] == b'.' {
                let call_start = end + 1;
                let mut call_end = call_start;
                while call_end < bytes.len() && is_ident(bytes[call_end]) {
                    call_end += 1;
                }
                if call_end > call_start && bytes[call_start].is_ascii_lowercase() {
                    out.push((masked[index..end].to_string(), index));
                }
            }
            index = end.max(index + 1);
        } else {
            index += 1;
        }
    }
    out
}

fn one_line(text: &str) -> String {
    let joined: Vec<&str> = text.split_whitespace().collect();
    let line = joined.join(" ");
    if line.chars().count() > 300 {
        let mut clipped: String = line.chars().take(300).collect();
        clipped.push_str("...");
        clipped
    } else {
        line
    }
}

#[cfg(test)]
#[path = "screen_lint_tests.rs"]
mod tests;
