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

//! One file's artifacts and references (plans/archive/design-dev-aide.md 7.1), read from its text alone: what it defines,
//! with each definition's line, and each reference the rules of [`crate::refs`] find, with the artifact it is
//! made in. Pure, so the server's index, the model-only index of `moqui refs` and the tests share it.

use std::collections::HashMap;
use std::sync::LazyLock;

use moqui_db::json_field::{JsonKey, CUSTOM_FIELDS, JSON_TYPE};
use moqui_lib::node::MNode;
use regex::Regex;

pub use super::parameter::{parameter_id, parameter_name, parse_parameter_id};
use super::parameter::{parameter_row, ParamDirection, ParamPlace, ParamSpec};
use crate::refs::{self, RefKind};
use crate::ArtifactKind;

/// One artifact a file defines.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactRow {
    /// `entity:<full name>`, `field:<entity>.<field>`, `service:<name>`, `screen:<location>`,
    /// `transition:<screen location>#<name>:<method>` (default `any`), `form:<screen location>#<name>`,
    /// `form-field:<screen location>#<form>@<field>`, `subscreen:<screen location>#<item>`,
    /// `ext:<screen location>#<ext-action|ext-panel>:<name>`, `agent-tool:<screen location>#<name>` (an
    /// `agent-tool` or an `agent-tool-include`), `anchor:<screen location>#<name>` (a `screen-extend`'s
    /// own transitions, forms, form fields, subscreens items, ext items and agent tools by its location), `screen-extend:<location>`,
    /// `extend-entity:<location>#<entity>`, `relationship:<entity>@<[title#]related entity>`, `index:<entity>@<name>`,
    /// `view-member:<view entity>@<entity alias>`, `seca:<location>#<key>` (and `eeca`, `emeca`, `giteca`; the key is
    /// [`eca_key`]), `rest:<path>`, `rest:<path>:<method>` (lowercase HTTP method), `artifact-group:<artifactGroupId>`
    /// (a row's, `super::rows`), `data:<location>`,
    /// `record:<entity>:<pk values>` ([`record_id`]), `widget-template:<location>#<name>`, `script:<location>`,
    /// `skill:<location>`, and
    /// `parameter:<owner id>@<in|out|path>.<name>` ([`parameter_id`]): a service's in or out parameter
    /// (`parameter:service:a.B.verb#Noun@in.aId`, a nested one by its dotted path, `@in.order.items`), a screen's
    /// (`parameter:screen:component://c/screen/A.xml@in.aId`), a transition's (`parameter:transition:<screen>#save:post@in.aId`,
    /// a `path-parameter` `@path.aId`; and, origin [`ORIGIN_SERVICE_CALL`], from the service its own `service-call`
    /// calls: `@out.<name>` for each out-parameter, `@in.<name>` for each in-parameter when the call passes the
    /// request), a REST method's route parameter (`parameter:rest:/a/{aId}:post@path.aId`). Every owner kind makes its
    /// parameter rows by [`super::parameter::parameter_row`].
    pub id: String,
    pub kind: String,
    pub name: String,
    pub short_name: String,
    pub component: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Empty for an artifact a file defines; `derived` for one the index makes ([`ORIGIN_DERIVED`]): an entity-auto
    /// service no file defines, with its parameters from the entity's fields.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub origin: String,
    /// What a service, form or transition declares to be filled in from elsewhere, for the index's expansions
    /// ([`super::resolve::Resolver::expand`]; [`join_marks`], [`split_marks`]), or what a HEMP item is besides
    /// ([`super::hemp`]: a tombstone, its earlier references, an activity's pin); empty for any other artifact: a
    /// service's `auto-parameters` and `implements`, a form's `auto-fields-entity`,
    /// `auto-fields-service`, `extends` and transition, a transition's calls. Each mark is words separated by spaces, the
    /// marks by `; `:
    /// - `auto-parameters <in|out> <entity, - for the service's noun> <all|pk|nonpk> <required true|false> <excludes>
    ///   <the parameters written before it>`
    /// - `implements <service> <required true|false|->`
    /// - a view entity's `member <entity-alias> <entity>` and `alias-all <entity-alias> <prefix, -> <excludes>`, and its
    ///   alias's `alias <entity-alias> <field> <type>` (each `-` when not written)
    /// - `auto-fields-entity <entity> <all|pk|nonpk> <field-type> <excludes>` and
    ///   `auto-fields-service <service> <in|out|all> <field-type> <excludes>`
    /// - `extends <location#form, or form of the same screen>`
    /// - `transition <name>` (of the same screen) or `transition-path <screen path>`
    /// - `call <service> <passes the request y|n> <field-maps from=to>`
    /// - `service-call <service>`: a transition's own `service-call`, or a REST method's `service`, whose parameters are
    ///   the transition's or the method's
    ///
    /// A list is comma separated, `-` when empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub marks: String,
}

/// The origin of an artifact or reference the index makes rather than reads (an entity-auto service and its
/// parameters, [`super::resolve::Resolver::derive`]).
pub const ORIGIN_DERIVED: &str = "derived";

/// The origin of a directory subscreen's reference, made from the directory a screen is in rather than read from an
/// element ([`RefRow::ref_type`]).
pub const ORIGIN_DIRECTORY: &str = "directory";

/// The end of the id of a subscreens item a conf mounts (`screen-facade/screen/subscreens-item` of a `MoquiConf.xml`):
/// `subscreen:<screen location>#<name>@conf`, in the pseudo file [`CONF_PATH`].
pub const CONF_ITEM: &str = "@conf";

/// The end of the id of a subscreens item a `moqui.screen.SubscreensItem` row mounts: `subscreen:<screen>#<name>@row`,
/// or `...@row:<userGroupId>` for a row of a user group.
pub const ROW_ITEM: &str = "@row";

/// The pseudo file of the conf's screen mounts.
pub const CONF_PATH: &str = "conf:screen-facade";

/// The mark a `no-sub-path` subscreens item's summary (its location) ends with.
pub const NO_SUB_PATH_MARK: &str = ", no-sub-path";

/// How a transition's summary starts when it calls a service: `calls <service>` (its `service-call`).
pub const CALLS_MARK: &str = "calls ";

/// A part of a transition's summary: its `service-call` has an `in-map` of its own, so it takes none of the request's
/// parameters.
pub const OWN_IN_MAP_MARK: &str = "own in-map";

/// A part of a transition's summary: `request to <service>`, a service of its actions it passes the request's
/// parameters to (`in-map="true"` or `in-map="context"`).
pub const REQUEST_MARK: &str = "request to ";

/// The owner of the parameter id of a form field's binding into a transition named by a path
/// (`parameter:screen-path:<screen location>#<path>@in.<field>`): the resolver names the service it reaches
/// ([`super::resolve::Resolver::resolve_binding`]).
pub const SCREEN_PATH_OWNER: &str = "screen-path:";

/// The pseudo file of the derived artifacts.
pub const DERIVED_PATH: &str = "derived:entity-auto";

/// The origins of the artifacts and bindings the index expands from what an artifact declares
/// ([`super::resolve::Resolver::expand`]): a service's parameters from its `auto-parameters` and `implements`, a form's
/// fields from its `auto-fields-entity`, `auto-fields-service` and `extends`, a transition's and a REST method's
/// parameters from its service, a view entity's aliases from its `alias-all`.
pub const EXPANDED_ORIGINS: [&str; 7] = [
    "auto-parameters",
    "implements",
    "auto-fields-entity",
    "auto-fields-service",
    "extends",
    ORIGIN_SERVICE_CALL,
    ORIGIN_ALIAS_ALL,
];

/// The origin of a transition's parameter the index expands from the service its own `service-call` calls: each
/// out-parameter of the service, and each in-parameter when the call passes the request's parameters and the
/// transition declares no parameter of its name ([`super::resolve::Resolver::expand`]); and of a REST method's from the
/// service it runs, which takes the request's parameters, with the binding of each path parameter into the service.
pub const ORIGIN_SERVICE_CALL: &str = "service-call";

/// The origin of a view entity's alias the index expands from an `alias-all`: one for each field of the member entity
/// (but `lastUpdatedStamp`, the excluded ones and a name an alias has already), `prefix` and the field's name with its
/// first letter upper-cased when it has a prefix, as `moqui_db::model::view`'s `expand_alias_alls`.
pub const ORIGIN_ALIAS_ALL: &str = "alias-all";

/// Whether `origin` is one of [`EXPANDED_ORIGINS`].
#[must_use]
pub fn is_expanded(origin: &str) -> bool {
    EXPANDED_ORIGINS.contains(&origin)
}

/// `marks` as an artifact keeps them ([`ArtifactRow::marks`]).
#[must_use]
pub fn join_marks(marks: &[String]) -> String {
    marks.join("; ")
}

/// An artifact's marks, one by one ([`ArtifactRow::marks`]).
#[must_use]
pub fn split_marks(marks: &str) -> Vec<&str> {
    marks.split("; ").filter(|mark| !mark.is_empty()).collect()
}

/// A list for a mark: comma separated, `-` when empty.
fn mark_list(items: &[String]) -> String {
    if items.is_empty() {
        "-".to_string()
    } else {
        items.join(",")
    }
}

/// What a reference names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToKind {
    Entity,
    Service,
    /// A field of the entity in `scope`.
    Field,
    /// A resource location: a screen, script or any file.
    Location,
    /// A screen by location, or by its path under a `screen` directory.
    Screen,
    /// A transition of the screen in `scope`.
    Transition,
    /// A named form, container or section of the base screen in `scope`.
    Anchor,
    /// A transition of a `screen-extend`: the base screen's transition of that name, which it replaces, else none (a
    /// transition it adds).
    TransitionAnchor,
    /// An in-parameter of the service in `scope` (a `field-map`'s `field-name`).
    Parameter,
    /// A screen path written in the screen at `scope` (a `link`'s or a response's `url`, a form's `transition`, a
    /// `subscreens` `default-item` or `conditional-default` `item`): `../Assignments`, `EditTask`, `Sub/Screen/trans`,
    /// `/apps/a/B`, `//Commons/Party`. It resolves to the screen or transition it reaches
    /// ([`super::resolve::Resolver::screen_path`]).
    ScreenPath,
    /// A tool for agents of the screen at `scope`, as an `agent-tool-include` names it.
    AgentTool,
    /// A REST resource by its path (`/mantle/orders`), as an artifact group's member names it.
    Rest,
    /// An artifact by its exact index id: a HEMP link's `artifact` and a board's `artifact:` link, and a HEMP link's
    /// `file` as `file:<location>` (plans/archive/Dev-HEMP.md §3.1, §3.5). Resolved by the id alone, never loosely as a
    /// screen or an entity is; a `file:` id with no artifact (a file with no tag) resolves, to none, while the file
    /// exists.
    Id,
    /// A HEMP file or item by its reference with its component (`my-site:story/FulfilOrder#a7k2`): a HEMP link's `ref`,
    /// an activity's `actors` and `detail`, a board's `hemp:` link and a tag. Resolved exactly, through the references
    /// the HEMP artifacts are named by, then by an alias (an item's `was`), as [`super::hemp`] says.
    Hemp,
}

/// The scope of an artifact group member's reference whose name is a pattern (`nameIsPattern="Y"`): it is one
/// reference for each artifact of its kind whose name the pattern matches whole, as Moqui's `String.matches`
/// ([`super::resolve::Resolver::expand_patterns`]), and an unresolved one while it matches none.
pub const PATTERN_SCOPE: &str = "pattern";

impl ToKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Entity => "entity",
            Self::Service => "service",
            Self::Field => "field",
            Self::Location => "location",
            Self::Screen => "screen",
            Self::Transition => "transition",
            Self::Anchor => "anchor",
            Self::TransitionAnchor => "transition-anchor",
            Self::Parameter => "parameter",
            Self::ScreenPath => "screen-path",
            Self::AgentTool => "agent-tool",
            Self::Rest => "rest",
            Self::Id => "id",
            Self::Hemp => "hemp",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "entity" => Self::Entity,
            "service" => Self::Service,
            "field" => Self::Field,
            "location" => Self::Location,
            "screen" => Self::Screen,
            "transition" => Self::Transition,
            "anchor" => Self::Anchor,
            "transition-anchor" => Self::TransitionAnchor,
            "parameter" => Self::Parameter,
            "screen-path" => Self::ScreenPath,
            "agent-tool" => Self::AgentTool,
            "rest" => Self::Rest,
            "id" => Self::Id,
            "hemp" => Self::Hemp,
            _ => return None,
        })
    }
}

/// One reference made in a file.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefRow {
    pub from: String,
    pub to_kind: ToKind,
    pub to_name: String,
    /// What the name is relative to: a field's entity, a parameter's service, or an anchor's/transition's screen.
    pub to_scope: String,
    /// How it refers: the element that makes it (`entity-find`, `service-call`, `relationship`, `member-entity`,
    /// `subscreens-item`), `extend` for an extension's target, `anchor` for a named anchor of a base screen,
    /// `implements`, `link`, `script` for a string in a script, `data` for a data file's records, `default-item` and
    /// `conditional-default` for a screen's default subscreen (its `subscreens@default-item`, a conf's
    /// `default-subscreen`, a `SubscreensItem` row's `makeDefault`) and the conditional ones. A screen in a directory
    /// beside a screen of the directory's name (`Foo/Bar.xml` and `Foo.xml`) is that screen's directory subscreen: a
    /// `subscreens-item` reference from the parent screen (`screen:<Foo.xml>`, its location in `to_scope`) to the
    /// screen, read from the subscreen's file, with origin [`ORIGIN_DIRECTORY`].
    pub ref_type: String,
    pub line: u32,
    pub column: u32,
    /// The artifact it resolves to, once resolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_id: Option<String>,
    pub resolved: bool,
    /// What it does to its target: `call`, `find`, `create`, `update`, `store`, `delete`, `read`, or empty when it
    /// only names it (a relationship, an extension, a link).
    pub operation: String,
    /// Where it was read from: `xml`, `js`, `groovy` (a script file or an inline `<script>`), `db` (a row of the
    /// database), `observed` (a call on the artifact stack), `ai` or `derived`.
    pub origin: String,
    /// The hash of the file it was read from ([`super::hash_of`]).
    pub origin_hash: String,
    /// The pin of a HEMP link as written ([`crate::hemp::pin`]), of a type that carries one; of a link that is a record,
    /// [`crate::hemp::pin::RECORD`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
}

/// One value that flows into (`in`) or out of (`out`) a parameter or field at a call site: a `field-map` of a
/// `service-call` passing a literal, a parameter of the caller, a context value or an expression to the callee's
/// in-parameter.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BindingRow {
    /// The call site: a service, transition, screen, form or script.
    pub from: String,
    /// A `parameter:` id ([`parameter_id`]) or a `field:` id.
    pub to_id: String,
    /// `in` (passed in) or `out` (read back).
    pub direction: String,
    /// `literal`, `parameter`, `context`, `expression` or `unknown`; `form-field` for a field of a form that submits to
    /// a transition calling the service (from the form, the field's id in `source_id`, its name in `source_text`).
    pub source_kind: String,
    /// The literal, the name or the expression as written.
    pub source_text: String,
    /// The parameter id the value comes from, for a `parameter` source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    /// A form field's binding into a transition by its path: the id it is written with
    /// (`parameter:screen-path:<screen>#<path>@in.<field>`, [`SCREEN_PATH_OWNER`]), which `to_id` is resolved from again
    /// when the screens change ([`super::resolve::Resolver::resolve_binding`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_path: Option<String>,
    pub origin: String,
    pub origin_hash: String,
    pub line: u32,
}

/// What a file defines and refers to.
#[derive(Clone, Debug, Default)]
pub struct FileIndex {
    pub artifacts: Vec<ArtifactRow>,
    pub refs: Vec<RefRow>,
    pub bindings: Vec<BindingRow>,
}

/// What reading a data record needs of the entity model: an entity's full name and primary key, and where a nested
/// record's relationship leads. The server's and a project's index answer from their entity model; without one
/// ([`NoModel`]) records are not indexed, and a relationship keeps its related entity's name as written.
pub trait RecordModel {
    /// The full name and the primary key field names of the entity `name` (full, short or short alias).
    fn keys(&self, name: &str) -> Option<(String, Vec<String>)>;
    /// The full name of the entity the relationship `name` of `entity` leads to, with its key map (a field of `entity`,
    /// the field of the related entity it fills).
    fn related(&self, entity: &str, name: &str) -> Option<(String, Vec<(String, String)>)>;
}

/// No entity model: records are not indexed.
pub struct NoModel;

impl RecordModel for NoModel {
    fn keys(&self, _name: &str) -> Option<(String, Vec<String>)> {
        None
    }

    fn related(&self, _entity: &str, _name: &str) -> Option<(String, Vec<(String, String)>)> {
        None
    }
}

/// The longest id the index keeps (`DevArtifact.devArtifactId` is `text-medium`); a record with a longer one is left out.
const MAX_ID: usize = 255;

/// The file being read: where it is and what kind of file it is.
#[derive(Clone, Debug)]
pub struct FileInfo<'a> {
    pub path: &'a str,
    /// `component://<component>/<path in it>`.
    pub location: &'a str,
    pub component: &'a str,
    pub kind: ArtifactKind,
}

/// The index kind of a file, or `None` when the index does not read files of its kind.
#[must_use]
pub fn file_kind(kind: ArtifactKind) -> Option<&'static str> {
    Some(match kind {
        ArtifactKind::Entity => "entity",
        ArtifactKind::Eeca => "eeca",
        ArtifactKind::Service => "service",
        ArtifactKind::Seca => "seca",
        ArtifactKind::Rest => "rest",
        ArtifactKind::Screen => "screen",
        ArtifactKind::ScreenExtend => "screen-extend",
        ArtifactKind::Data => "data",
        ArtifactKind::Script => "script",
        ArtifactKind::Skill => "skill",
        // a template directory's widget templates (the index reads its XML files only)
        ArtifactKind::ScreenText => "template",
        ArtifactKind::Hemp => "hemp",
        ArtifactKind::Board => "board",
        _ => return None,
    })
}

/// The index kind of the file of `kind` at `location`: [`file_kind`], or `code` for a file the index reads only for its
/// tags ([`super::hemp::is_tag_scanned`]: Rust in a component's `src/`, a `.qvue`, a `.fancy`, client JavaScript and
/// CSS, a documentation page).
#[must_use]
pub fn file_kind_at(kind: ArtifactKind, location: &str) -> Option<&'static str> {
    if super::hemp::is_tag_scanned(kind, location) {
        return Some("code");
    }
    file_kind(kind)
}

/// Read `text`, the content of the file `info` describes, with no entity model ([`NoModel`]). A file that does not
/// parse is an error naming why.
///
/// # Errors
///
/// Returns the parse error's text when an XML file does not parse.
pub fn extract(info: &FileInfo<'_>, text: &str) -> Result<FileIndex, String> {
    extract_with(info, text, &NoModel)
}

/// [`extract`] with the entity model `model`, which names a data record's entity and primary key.
///
/// # Errors
///
/// Returns the parse error's text when an XML file does not parse.
pub fn extract_with(info: &FileInfo<'_>, text: &str, model: &dyn RecordModel) -> Result<FileIndex, String> {
    if super::hemp::is_tag_scanned(info.kind, info.location) {
        return Ok(super::hemp::scanned_file(info, text));
    }
    match info.kind {
        ArtifactKind::Hemp => return super::hemp::xml_file(info, text, &super::hash_of(text)),
        ArtifactKind::Board => return super::hemp::board_file(info, text, &super::hash_of(text)),
        _ => {}
    }
    let mut out = Reader {
        info,
        model,
        index: FileIndex::default(),
        origin: match info.kind {
            ArtifactKind::Script => script_origin(info.location),
            _ => "xml",
        },
        hash: super::hash_of(text),
        tags: HashMap::new(),
    };
    match info.kind {
        ArtifactKind::Script => out.script_file(text),
        ArtifactKind::Skill => out.skill_file(text),
        ArtifactKind::Data if !info.path.ends_with(".xml") => {}
        // a template directory's other files are no widget templates: an XML include has its tags read
        ArtifactKind::ScreenText if !info.path.ends_with(".xml") => {}
        ArtifactKind::ScreenText if !text.contains("<widget-templates") => {
            return Ok(super::hemp::scanned_file(info, text));
        }
        _ => {
            let root = MNode::parse_text(info.path, text).map_err(|err| err.to_string())?;
            out.tags = super::hemp::xml_tags(text);
            out.xml_file(&root);
        }
    }
    Ok(out.index)
}

struct Reader<'a> {
    info: &'a FileInfo<'a>,
    model: &'a dyn RecordModel,
    index: FileIndex,
    /// The origin of the references read: `xml`, or a script file's language.
    origin: &'static str,
    /// The file's hash, each reference's `origin_hash`.
    hash: String,
    /// The HEMP tags before the elements of an XML file, by the element's line and column ([`super::hemp::xml_tags`]).
    tags: HashMap<(u32, u32), Vec<crate::hemp::Reference>>,
}

/// The language of a script at `location`, by its extension: `groovy`, else `js`.
fn script_origin(location: &str) -> &'static str {
    if location.ends_with(".groovy") || location.ends_with(".gy") {
        "groovy"
    } else {
        "js"
    }
}

/// The value fields an actions block holds (`entity-make-value` and `entity-find-one`), keyed by the block's position
/// and the field's name: the entity each holds, and the make-value reference whose operation the first
/// `entity-create`, `entity-update` or `entity-delete` on it sets.
type ValueFields = std::collections::HashMap<(u32, u32, String), (String, Option<usize>)>;

impl Reader<'_> {
    fn artifact(
        &mut self,
        id: String,
        kind: &str,
        name: &str,
        node: Option<&MNode>,
        summary: String,
        parent: Option<String>,
    ) {
        let short_name = short_of(kind, name);
        self.index.artifacts.push(ArtifactRow {
            id,
            kind: kind.to_string(),
            name: name.to_string(),
            short_name,
            component: self.info.component.to_string(),
            path: self.info.path.to_string(),
            line: node.map_or(1, MNode::line),
            column: node.map_or(1, MNode::column),
            summary,
            parent,
            origin: String::new(),
            marks: String::new(),
        });
    }

    /// Record the parameter `spec` of `owner`, declared by `node` ([`parameter_row`]).
    fn parameter(&mut self, owner: &str, spec: &ParamSpec, node: &MNode) {
        let place = ParamPlace {
            component: self.info.component,
            path: self.info.path,
            line: node.line(),
            column: node.column(),
            origin: "",
        };
        self.index.artifacts.push(parameter_row(owner, spec, &place));
    }

    #[allow(clippy::too_many_arguments)]
    fn reference(
        &mut self,
        from: &str,
        to_kind: ToKind,
        to_name: &str,
        to_scope: &str,
        ref_type: &str,
        line: u32,
        column: u32,
    ) {
        self.index.refs.push(RefRow {
            from: from.to_string(),
            to_kind,
            to_name: to_name.to_string(),
            to_scope: to_scope.to_string(),
            ref_type: ref_type.to_string(),
            line,
            column,
            to_id: None,
            resolved: false,
            operation: default_operation(to_kind, ref_type, to_name).to_string(),
            origin: self.origin.to_string(),
            origin_hash: self.hash.clone(),
            pin: None,
        });
    }

    /// Set the marks of the artifact just made ([`ArtifactRow::marks`]).
    fn mark_last(&mut self, marks: &[String]) {
        if let Some(last) = self.index.artifacts.last_mut() {
            last.marks = join_marks(marks);
        }
    }

    /// Set the operation of the reference just made.
    fn last_operation(&mut self, operation: &str) {
        if let Some(last) = self.index.refs.last_mut() {
            last.operation = operation.to_string();
        }
    }

    fn file_id(&self) -> String {
        format!("file:{}", self.info.location)
    }

    /// The tags before `node` (plans/archive/Dev-HEMP.md §3.4): from the artifact it made, the first made since `made`
    /// when it is at the element, else from `from`, the artifact the element is in.
    fn element_tags(&mut self, node: &MNode, made: usize, from: &str) {
        let Some(refs) = self.tags.remove(&(node.line(), node.column())) else {
            return;
        };
        let own = self
            .index
            .artifacts
            .get(made)
            .filter(|artifact| artifact.line == node.line() && artifact.column == node.column())
            .map(|artifact| artifact.id.clone());
        let from = own.as_deref().unwrap_or(from).to_string();
        for reference in &refs {
            self.tag(&from, reference, node.line(), node.column());
        }
    }

    /// A `hemp-tag` reference from `from`.
    fn tag(&mut self, from: &str, reference: &crate::hemp::Reference, line: u32, column: u32) {
        let row = super::hemp::tag_ref(from, reference, (line, column), self.origin, &self.hash);
        self.index.refs.push(row);
    }

    fn xml_file(&mut self, root: &MNode) {
        let location = self.info.location.to_string();
        let file_from = match self.info.kind {
            ArtifactKind::Screen => {
                let title = root
                    .attribute("default-menu-title")
                    .or_else(|| root.attribute("menu-title"))
                    .unwrap_or_default();
                let id = format!("screen:{location}");
                self.artifact(id.clone(), "screen", &location, Some(root), title, None);
                // a path may go on past it: the rest is extra path ([`super::resolve::Resolver::screen_path`])
                if root.attribute_is("allow-extra-path", "true") {
                    self.mark_last(&["allow-extra-path".to_string()]);
                }
                // a directory subscreen of the screen of its directory's name
                if let Some(parent) = super::resolve::directory_parent(&location) {
                    let from = format!("screen:{parent}");
                    // no line: the file's own lines are its definitions
                    self.reference(&from, ToKind::Screen, &location, &parent, "subscreens-item", 0, 0);
                    if let Some(last) = self.index.refs.last_mut() {
                        last.origin = ORIGIN_DIRECTORY.to_string();
                    }
                }
                id
            }
            ArtifactKind::ScreenExtend => {
                let base = extended_location(&location);
                let id = format!("screen-extend:{location}");
                self.artifact(
                    id.clone(),
                    "screen-extend",
                    &location,
                    Some(root),
                    format!("extends {base}"),
                    None,
                );
                self.reference(&id, ToKind::Screen, &base, "", "extend", root.line(), root.column());
                for node in root.child_iter() {
                    let element = node.name();
                    if !matches!(
                        element.as_str(),
                        "widgets-extend" | "form-single" | "form-list" | "section" | "section-iterate" | "transition"
                    ) {
                        continue;
                    }
                    if let Some(name) = node.attribute("name").filter(|name| refs::is_literal(name)) {
                        // a transition merges by name: it replaces the base screen's transition of its name, else adds one
                        let kind = if element == "transition" {
                            ToKind::TransitionAnchor
                        } else {
                            ToKind::Anchor
                        };
                        self.reference(&id, kind, &name, &base, "anchor", node.line(), node.column());
                    }
                }
                id
            }
            ArtifactKind::Data => {
                let id = format!("data:{location}");
                let kind = root.attribute("type").unwrap_or_default();
                self.artifact(id.clone(), "data", &location, Some(root), kind, None);
                let mut seen = std::collections::BTreeSet::new();
                for node in root.child_iter() {
                    let name = node.name();
                    if name.contains('.') && seen.insert(name.clone()) {
                        self.reference(&id, ToKind::Entity, &name, "", "data", node.line(), node.column());
                    }
                }
                self.records(root, &id);
                // a data file's tags name it, wherever they are
                let mut tags: Vec<_> = std::mem::take(&mut self.tags).into_iter().collect();
                tags.sort_by_key(|(at, _)| *at);
                for ((line, column), refs) in tags {
                    for reference in &refs {
                        self.tag(&id, reference, line, column);
                    }
                }
                return;
            }
            _ => self.file_id(),
        };
        let prefix = service_prefix(&location);
        let mut counts: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
        let mut values = ValueFields::new();
        let mut stack = vec![(root.clone(), file_from, String::new())];
        // in document order: a value field's make-value comes before the create, update or delete on it
        while let Some((node, from, parent)) = stack.pop() {
            let element = node.name();
            let made = self.index.artifacts.len();
            let from = self
                .definition(&node, &element, &parent, &from, &prefix, &mut counts)
                .unwrap_or(from);
            if !self.tags.is_empty() {
                self.element_tags(&node, made, &from);
            }
            let first_ref = self.index.refs.len();
            self.attribute_refs(&node, &element, &from);
            self.value_operations(&node, &element, &from, first_ref, &mut values);
            if element == "field-map" {
                self.field_map_binding(&node, &from);
            }
            if element == "script" {
                if let Some(text) = node.text() {
                    // an inline script is Groovy unless it says it is JavaScript
                    let origin = match node.attribute("lang").or_else(|| node.attribute("type")) {
                        Some(lang) if lang.contains("js") || lang.contains("javascript") => "js",
                        _ => "groovy",
                    };
                    self.script_refs(&from, &text, node.line(), origin, false);
                }
            }
            let children: Vec<MNode> = node.child_iter().collect();
            for child in children.into_iter().rev() {
                stack.push((child, from.clone(), element.clone()));
            }
        }
    }

    /// The field an entity's `custom-fields="true"` adds.
    fn custom_fields(&mut self, node: &MNode, entity: &str) {
        if node.attribute_is("custom-fields", "true") {
            self.artifact(
                format!("field:{entity}.{CUSTOM_FIELDS}"),
                "field",
                &format!("{entity}.{CUSTOM_FIELDS}"),
                Some(node),
                JSON_TYPE.to_string(),
                Some(format!("entity:{entity}")),
            );
        }
    }

    /// The artifact `node` defines, when it defines one, recorded; answers its id, which the references inside it
    /// are made from.
    fn definition(
        &mut self,
        node: &MNode,
        element: &str,
        parent: &str,
        from: &str,
        prefix: &str,
        counts: &mut std::collections::BTreeMap<String, u32>,
    ) -> Option<String> {
        let location = self.info.location;
        match (self.info.kind, element) {
            (ArtifactKind::Entity | ArtifactKind::Eeca, "entity" | "view-entity") => {
                let full = full_entity_name(node)?;
                let id = format!("entity:{full}");
                let summary = description(node).unwrap_or_else(|| {
                    node.attribute("group")
                        .map(|group| format!("group {group}"))
                        .unwrap_or_default()
                });
                self.artifact(id.clone(), element, &full, Some(node), summary, None);
                if element == "view-entity" {
                    self.mark_last(&view_marks(node));
                }
                self.custom_fields(node, &full);
                Some(id)
            }
            (ArtifactKind::Entity, "extend-entity") => {
                let full = full_entity_name(node)?;
                let id = format!("extend-entity:{location}#{full}");
                self.artifact(
                    id.clone(),
                    "extend-entity",
                    &full,
                    Some(node),
                    format!("extends {full}"),
                    None,
                );
                self.custom_fields(node, &full);
                Some(id)
            }
            (ArtifactKind::Entity, "field" | "alias") => {
                let entity = entity_of(from)?.to_string();
                let name = node.attribute("name")?;
                let mut summary = node
                    .attribute("type")
                    .or_else(|| node.attribute("field").map(|field| format!("alias of {field}")))
                    .unwrap_or_default();
                // the primary key, which the entity-auto services derived from the fields take (resolve.rs)
                if node.attribute_is("is-pk", "true") {
                    summary.push_str(PK_MARK);
                }
                let parent_id = format!("entity:{entity}");
                self.artifact(
                    format!("field:{entity}.{name}"),
                    "field",
                    &format!("{entity}.{name}"),
                    Some(node),
                    summary,
                    Some(parent_id),
                );
                if element == "alias" {
                    self.mark_last(&[alias_mark(node)]);
                }
                None
            }
            (ArtifactKind::Entity, "relationship") => {
                let entity = entity_of(from)?.to_string();
                let related = node
                    .attribute("related")
                    .or_else(|| node.attribute("related-entity-name"))
                    .filter(|name| !name.is_empty())?;
                // Moqui's relationship name: `title#` and the related entity's full name
                let full = self
                    .model
                    .keys(&related)
                    .map_or_else(|| related.clone(), |(full, _)| full);
                let key = match node.attribute("title").filter(|title| !title.is_empty()) {
                    Some(title) => format!("{title}#{full}"),
                    None => full,
                };
                let mut summary = format!("{} {related}", node.attribute("type").unwrap_or_default());
                if let Some(alias) = node.attribute("short-alias").filter(|alias| !alias.is_empty()) {
                    summary.push_str(&format!(", short-alias {alias}"));
                }
                let id = format!("relationship:{entity}@{key}");
                self.artifact(
                    id.clone(),
                    "relationship",
                    &format!("{entity}@{key}"),
                    Some(node),
                    summary,
                    Some(format!("entity:{entity}")),
                );
                Some(id)
            }
            (ArtifactKind::Entity, "index") => {
                let entity = entity_of(from)?.to_string();
                let name = node.attribute("name").filter(|name| !name.is_empty())?;
                let fields: Vec<String> = node
                    .child_iter()
                    .filter(|child| child.has_name("index-field"))
                    .filter_map(|child| child.attribute("name"))
                    .collect();
                let unique = if node.attribute_is("unique", "true") {
                    "unique: "
                } else {
                    ""
                };
                let id = format!("index:{entity}@{name}");
                self.artifact(
                    id.clone(),
                    "index",
                    &format!("{entity}@{name}"),
                    Some(node),
                    format!("{unique}{}", fields.join(", ")),
                    Some(format!("entity:{entity}")),
                );
                Some(id)
            }
            (ArtifactKind::Entity, "index-field") if parent == "index" => {
                let entity = from.strip_prefix("index:")?.rsplit_once('@')?.0.to_string();
                let name = node.attribute("name").filter(|name| refs::is_literal(name))?;
                self.reference(
                    from,
                    ToKind::Field,
                    &name,
                    &entity,
                    "index-field",
                    node.line(),
                    node.column(),
                );
                None
            }
            (ArtifactKind::Entity, "member-entity" | "member-relationship") if parent == "view-entity" => {
                let view = from.strip_prefix("entity:")?.to_string();
                let alias = node.attribute("entity-alias").filter(|alias| !alias.is_empty())?;
                let joined = node
                    .attribute("join-from-alias")
                    .filter(|alias| !alias.is_empty())
                    .map(|alias| format!(" from {alias}"))
                    .unwrap_or_default();
                let summary = if element == "member-entity" {
                    format!("{}{joined}", node.attribute("entity-name").unwrap_or_default())
                } else {
                    format!(
                        "relationship {}{joined}",
                        node.attribute("relationship").unwrap_or_default()
                    )
                };
                let id = format!("view-member:{view}@{alias}");
                self.artifact(
                    id.clone(),
                    "view-member",
                    &format!("{view}@{alias}"),
                    Some(node),
                    summary,
                    Some(format!("entity:{view}")),
                );
                Some(id)
            }
            (ArtifactKind::Entity, "seed-data") => {
                // seed records declared with an entity are its children
                let parent_id = entity_of(from).map(|entity| format!("entity:{entity}"));
                if let Some(parent_id) = parent_id {
                    self.records(node, &parent_id);
                }
                None
            }
            (ArtifactKind::Service, "service-include") if parent == "services" => {
                // a service by this file's name whose definition is the same verb and noun in another file
                let verb = node.attribute("verb").unwrap_or_default();
                let noun = node
                    .attribute("noun")
                    .map(|noun| format!("#{noun}"))
                    .unwrap_or_default();
                let name = if prefix.is_empty() {
                    format!("{verb}{noun}")
                } else {
                    format!("{prefix}.{verb}{noun}")
                };
                let location = node.attribute("location").unwrap_or_default();
                let included_prefix = service_prefix(&location);
                let included = if included_prefix.is_empty() {
                    format!("{verb}{noun}")
                } else {
                    format!("{included_prefix}.{verb}{noun}")
                };
                let id = format!("service:{name}");
                self.artifact(
                    id.clone(),
                    "service",
                    &name,
                    Some(node),
                    format!("includes {included}"),
                    None,
                );
                if refs::is_literal(&location) && !included_prefix.is_empty() {
                    self.reference(
                        &id,
                        ToKind::Service,
                        &included,
                        "",
                        "service-include",
                        node.line(),
                        node.column(),
                    );
                }
                Some(id)
            }
            (ArtifactKind::Service, "service") if parent == "services" => {
                let verb = node.attribute("verb").unwrap_or_default();
                let noun = node
                    .attribute("noun")
                    .map(|noun| format!("#{noun}"))
                    .unwrap_or_default();
                let name = if prefix.is_empty() {
                    format!("{verb}{noun}")
                } else {
                    format!("{prefix}.{verb}{noun}")
                };
                let id = format!("service:{name}");
                let summary =
                    description(node).unwrap_or_else(|| node.attribute("type").unwrap_or_else(|| "inline".to_string()));
                self.artifact(id.clone(), "service", &name, Some(node), summary, None);
                self.mark_last(&service_marks(node));
                Some(id)
            }
            (ArtifactKind::Service, "implements") => {
                if let Some(service) = node.attribute("service").filter(|name| refs::is_literal(name)) {
                    self.reference(
                        from,
                        ToKind::Service,
                        &service,
                        "",
                        "implements",
                        node.line(),
                        node.column(),
                    );
                }
                None
            }
            (ArtifactKind::Seca | ArtifactKind::Eeca, "seca" | "eeca" | "emeca" | "giteca") if parent != element => {
                let key = eca_key(node, element, counts);
                let id = format!("{element}:{location}#{key}");
                let on = match element {
                    "seca" => node
                        .attribute("service")
                        .map(|service| format!("{} {service}", node.attribute("when").unwrap_or_default())),
                    "eeca" => node.attribute("entity"),
                    "giteca" => node.attribute("event"),
                    _ => None,
                }
                .unwrap_or_default();
                self.artifact(id.clone(), element, &format!("{element} {key}"), Some(node), on, None);
                Some(id)
            }
            (ArtifactKind::Rest, "resource" | "id") if parent != "method" => {
                let name = rest_path(node);
                let id = format!("rest:{name}");
                self.artifact(
                    id.clone(),
                    "rest",
                    &name,
                    Some(node),
                    description(node).unwrap_or_default(),
                    None,
                );
                Some(id)
            }
            (ArtifactKind::Rest, "method") => {
                let method = node.attribute("type")?.to_ascii_lowercase();
                let id = format!("{from}:{method}");
                self.artifact(
                    id.clone(),
                    "rest",
                    &format!("{}:{method}", rest_path(node)),
                    Some(node),
                    format!("HTTP {method}"),
                    Some(from.to_string()),
                );
                // the service it runs, which takes the request's parameters: its parameters are the method's, and the
                // path parameters are bound into it (resolve/expand.rs)
                if let Some(service) = node
                    .first_named("service")
                    .and_then(|service| service.attribute("name"))
                    .filter(|name| is_mark_word(name) && refs::is_literal(name))
                {
                    self.mark_last(&[format!("service-call {service}")]);
                }
                // Each method binds the path variables of its route; inputs declared by its service stay there.
                let path = rest_path(node);
                let mut names = std::collections::BTreeSet::new();
                for segment in path.split('/') {
                    if let Some(name) = segment.strip_prefix('{').and_then(|value| value.strip_suffix('}')) {
                        names.insert(name.to_string());
                    }
                }
                let mut declaration = Some(node.clone());
                while let Some(at) = declaration {
                    for child in at.child_iter().filter(|child| {
                        child.has_name("path-parameter") || (at.has_name("method") && child.has_name("id"))
                    }) {
                        if let Some(name) = child.attribute("name") {
                            names.insert(name);
                        }
                    }
                    declaration = at.parent();
                }
                for name in names {
                    self.parameter(
                        &id,
                        &ParamSpec::new(ParamDirection::Path, &name, "String", "true"),
                        node,
                    );
                }
                Some(id)
            }
            (ArtifactKind::Rest, "service") if parent == "method" => {
                if let Some(name) = node.attribute("name").filter(|name| refs::is_literal(name)) {
                    self.reference(from, ToKind::Service, &name, "", "rest", node.line(), node.column());
                }
                None
            }
            (ArtifactKind::Rest, "entity") if parent == "method" || parent == "resource" => {
                if let Some(name) = node.attribute("name").filter(|name| refs::is_literal(name)) {
                    self.reference(from, ToKind::Entity, &name, "", "rest", node.line(), node.column());
                    // a method's entity operation is its HTTP method's, as the REST API runs it
                    let method = node
                        .parent()
                        .filter(|up| up.has_name("method"))
                        .and_then(|up| up.attribute("type"))
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    self.last_operation(match method.as_str() {
                        "get" => "find",
                        "post" => "create",
                        "put" => "store",
                        "patch" => "update",
                        "delete" => "delete",
                        _ => "",
                    });
                }
                None
            }
            (ArtifactKind::Service, "parameter") => {
                // in-parameters or out-parameters of a service, maybe inside another parameter (a Map's or List's)
                let mut names = vec![node.attribute("name")?];
                let mut up = node.parent();
                while let Some(ancestor) = up.as_ref().filter(|ancestor| ancestor.has_name("parameter")) {
                    names.push(ancestor.attribute("name")?);
                    up = ancestor.parent();
                }
                let direction = match up?.name().as_str() {
                    "in-parameters" => ParamDirection::In,
                    "out-parameters" => ParamDirection::Out,
                    _ => return None,
                };
                names.reverse();
                let spec = ParamSpec::new(
                    direction,
                    &names.join("."),
                    &node.attribute("type").unwrap_or_else(|| "String".to_string()),
                    &node.attribute("required").unwrap_or_else(|| "false".to_string()),
                )
                .with_default(node.attribute("default-value").or_else(|| node.attribute("default")));
                self.parameter(from, &spec, node);
                // what it sets of a parameter of its name it merges into (an implemented service's, an auto one)
                let given: Vec<String> = [
                    ("type", node.attribute("type").is_some()),
                    ("required", node.attribute("required").is_some()),
                    (
                        "default",
                        node.attribute("default-value").is_some() || node.attribute("default").is_some(),
                    ),
                ]
                .iter()
                .filter(|(_, set)| *set)
                .map(|(attribute, _)| (*attribute).to_string())
                .collect();
                self.mark_last(&[format!("given {}", mark_list(&given))]);
                None
            }
            (ArtifactKind::Screen | ArtifactKind::ScreenExtend, "parameter" | "path-parameter")
                if matches!(parent, "screen" | "transition" | "transition-include") =>
            {
                let name = node.attribute("name")?;
                let owner = if parent == "screen" {
                    format!("screen:{location}")
                } else {
                    from.to_string()
                };
                let direction = if element == "path-parameter" {
                    ParamDirection::Path
                } else {
                    ParamDirection::In
                };
                let required = element == "path-parameter" || node.attribute_is("required", "true");
                let spec = ParamSpec::new(
                    direction,
                    &name,
                    &node.attribute("type").unwrap_or_else(|| "String".to_string()),
                    &required.to_string(),
                )
                .with_default(node.attribute("value").or_else(|| node.attribute("from")));
                self.parameter(&owner, &spec, node);
                None
            }
            (ArtifactKind::Screen | ArtifactKind::ScreenExtend, "transition" | "transition-include") => {
                let name = node.attribute("name")?;
                let method = node
                    .attribute("method")
                    .unwrap_or_else(|| "any".to_string())
                    .to_ascii_lowercase();
                let id = format!("transition:{location}#{name}:{method}");
                let summary = transition_summary(node);
                self.artifact(
                    id.clone(),
                    "transition",
                    &name,
                    Some(node),
                    summary,
                    Some(self.screen_owner()),
                );
                self.mark_last(&call_marks(node));
                Some(id)
            }
            (ArtifactKind::Screen | ArtifactKind::ScreenExtend, "form-single" | "form-list") => {
                let name = node.attribute("name")?;
                let id = format!("form:{location}#{name}");
                let mut marks = form_marks(node);
                // a screen-extend's form may post to a transition of the base screen: not read as one of its own
                if self.info.kind == ArtifactKind::Screen {
                    if let Some(transition) = node.attribute("transition") {
                        let same_screen = self.url_refs(node, &id, &transition, "form");
                        self.form_bindings(node, &id, &transition, same_screen);
                        let transition = transition.trim();
                        if same_screen {
                            marks.push(format!("transition {transition}"));
                        } else if is_screen_path(transition) {
                            let path = transition.split(['?', '#']).next().unwrap_or_default();
                            marks.push(format!("transition-path {path}"));
                        }
                    }
                }
                // the form it extends, an edge for the browser
                if let Some((base, form)) = node
                    .attribute("extends")
                    .as_deref()
                    .and_then(|extends| extended_form(extends, location))
                {
                    self.reference(&id, ToKind::Anchor, &form, &base, "extends", node.line(), node.column());
                }
                self.artifact(
                    id.clone(),
                    "form",
                    &name,
                    Some(node),
                    element.to_string(),
                    Some(self.screen_owner()),
                );
                self.mark_last(&marks);
                Some(id)
            }
            (ArtifactKind::Screen | ArtifactKind::ScreenExtend, "field")
                if matches!(parent, "form-single" | "form-list") =>
            {
                // the references in a field stay the form's, so a screen's list of references keeps them
                let form = from.strip_prefix("form:")?;
                let name = node.attribute("name").filter(|name| !name.is_empty())?;
                let form_name = form.rsplit_once('#').map_or(form, |(_, name)| name);
                self.artifact(
                    format!("form-field:{form}@{name}"),
                    "form-field",
                    &format!("{form_name}@{name}"),
                    Some(node),
                    form_field_summary(node),
                    Some(from.to_string()),
                );
                // a field with no widget of its own (none, or an empty `default-field` that only sets a title) takes the
                // widget of a field of its name it merges into, as Moqui merges a field's `default-field`
                let widgets = node
                    .child_iter()
                    .filter(|child| matches!(child.name().as_str(), "default-field" | "conditional-field"))
                    .any(|child| child.child_iter().next().is_some());
                if !widgets {
                    self.mark_last(&["no-widget".to_string()]);
                } else if !is_filled(node) {
                    self.mark_last(&["unfilled".to_string()]);
                }
                None
            }
            (ArtifactKind::Screen | ArtifactKind::ScreenExtend, "subscreens-item") => {
                let name = node.attribute("name").filter(|name| !name.is_empty())?;
                let id = format!("subscreen:{location}#{name}");
                let mut summary = node.attribute("location").unwrap_or_default();
                if node.attribute_is("no-sub-path", "true") {
                    summary.push_str(NO_SUB_PATH_MARK);
                }
                self.artifact(
                    id.clone(),
                    "subscreen",
                    &name,
                    Some(node),
                    summary,
                    Some(self.screen_owner()),
                );
                Some(id)
            }
            (ArtifactKind::Screen | ArtifactKind::ScreenExtend, "ext-action" | "ext-panel") => {
                let name = node.attribute("name").filter(|name| !name.is_empty())?;
                let id = format!("ext:{location}#{element}:{name}");
                let mut summary = format!("{element}, slot {}", node.attribute("slot").unwrap_or_default());
                if let Some(label) = node.attribute("label").filter(|label| !label.is_empty()) {
                    summary.push_str(&format!(", {label}"));
                }
                if self.info.kind == ArtifactKind::Screen {
                    if let Some(transition) = node.attribute("transition") {
                        self.url_refs(node, &id, &transition, element);
                    }
                }
                self.artifact(id.clone(), "ext", &name, Some(node), summary, Some(self.screen_owner()));
                Some(id)
            }
            (ArtifactKind::Screen | ArtifactKind::ScreenExtend, "agent-tool" | "agent-tool-include") => {
                let name = node.attribute("name").filter(|name| !name.is_empty())?;
                let id = format!("agent-tool:{location}#{name}");
                let mut summary = node.attribute("title").unwrap_or_default();
                if element == "agent-tool-include" {
                    let from = node.attribute("location").unwrap_or_default();
                    summary = format!("from {from}");
                    self.reference(
                        &id,
                        ToKind::AgentTool,
                        &name,
                        &from,
                        "include",
                        node.line(),
                        node.column(),
                    );
                }
                self.artifact(
                    id.clone(),
                    "agent-tool",
                    &name,
                    Some(node),
                    summary,
                    Some(self.screen_owner()),
                );
                Some(id)
            }
            (ArtifactKind::ScreenText, "widget-template") if parent == "widget-templates" => {
                let name = node.attribute("name").filter(|name| !name.is_empty())?;
                let id = format!("widget-template:{location}#{name}");
                let summary = node.child_iter().next().map(|child| child.name()).unwrap_or_default();
                self.artifact(id.clone(), "widget-template", &name, Some(node), summary, None);
                Some(id)
            }
            // the default subscreen, and the conditional ones: edges from the screen to the item each names
            (ArtifactKind::Screen, "subscreens" | "conditional-default") => {
                let (attribute, ref_type) = if element == "subscreens" {
                    ("default-item", "default-item")
                } else {
                    ("item", "conditional-default")
                };
                if let Some(item) = node
                    .attribute(attribute)
                    .filter(|item| !item.is_empty() && refs::is_literal(item))
                {
                    let from = format!("screen:{location}");
                    self.reference(
                        &from,
                        ToKind::ScreenPath,
                        &item,
                        location,
                        ref_type,
                        node.line(),
                        node.column(),
                    );
                }
                None
            }
            (
                ArtifactKind::Screen,
                "link" | "default-response" | "success-response" | "error-response" | "conditional-response",
            ) => {
                let plain = node
                    .attribute("url-type")
                    .is_some_and(|kind| matches!(kind.as_str(), "plain" | "content"));
                if let Some(url) = node.attribute("url").filter(|_| !plain) {
                    self.url_refs(node, from, &url, "link");
                }
                None
            }
            (ArtifactKind::Screen, _) if in_widgets(node) => {
                if let Some(name) = node.attribute("name").or_else(|| node.attribute("id")) {
                    self.artifact(
                        format!("anchor:{location}#{name}"),
                        "anchor",
                        &name,
                        Some(node),
                        element.to_string(),
                        Some(format!("screen:{location}")),
                    );
                }
                None
            }
            _ => None,
        }
    }

    /// The artifact a screen file's transitions, forms and items belong to: its screen, or its `screen-extend`.
    fn screen_owner(&self) -> String {
        if self.info.kind == ArtifactKind::ScreenExtend {
            format!("screen-extend:{}", self.info.location)
        } else {
            format!("screen:{}", self.info.location)
        }
    }

    /// The records of a data file or a `seed-data` element, under `parent`. An element the model names no entity for
    /// is skipped, and the others go on.
    fn records(&mut self, container: &MNode, parent: &str) {
        for node in container.child_iter() {
            if let Some((entity, pk)) = self.model.keys(&data_element_key(&node.name())) {
                self.record(&node, &entity, &pk, &std::collections::BTreeMap::new(), parent);
            }
        }
    }

    /// One record, `record:<entity>:<pk values>` ([`record_id`]), and the records nested in it: a child element that is
    /// a relationship of `entity` (or the name of its related entity) is a record of the related entity whose key-map
    /// fields come from this one, as the data loader reads it. A record with a primary key value missing (one the
    /// loader sequences) or an id too long is not indexed; its nested records still are.
    fn record(
        &mut self,
        node: &MNode,
        entity: &str,
        pk: &[String],
        inherited: &std::collections::BTreeMap<String, String>,
        parent: &str,
    ) {
        // an empty value is none, as the loader takes it: a parent's value fills it
        let value_of = |field: &str| {
            node.attribute(field)
                .or_else(|| node.first_named(field).and_then(|child| child.text()))
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .or_else(|| inherited.get(field).cloned())
                .filter(|value| !value.is_empty())
        };
        let values: Option<Vec<String>> = pk.iter().map(|field| value_of(field)).collect();
        if let Some(values) = values.filter(|values| !values.is_empty()) {
            let id = record_id(entity, &values);
            if id.len() <= MAX_ID {
                let short = entity.rsplit('.').next().unwrap_or(entity);
                let summary = match node.attribute("description").filter(|text| !text.is_empty()) {
                    Some(description) => format!("{short}: {}", description.chars().take(160).collect::<String>()),
                    None => short.to_string(),
                };
                let name = id.strip_prefix("record:").unwrap_or(&id).to_string();
                self.artifact(id, "record", &name, Some(node), summary, Some(parent.to_string()));
            }
        }
        for child in node.child_iter() {
            let name = data_element_key(&child.name());
            if pk.contains(&name) {
                continue;
            }
            let Some((related, pairs)) = self.model.related(entity, &name) else {
                continue;
            };
            let Some((related, related_pk)) = self.model.keys(&related) else {
                continue;
            };
            let carried: std::collections::BTreeMap<String, String> = pairs
                .iter()
                .filter_map(|(field, related_field)| value_of(field).map(|value| (related_field.clone(), value)))
                .collect();
            self.record(&child, &related, &related_pk, &carried, parent);
        }
    }

    /// The reference a screen URL written in this screen makes: a transition of this file by its name
    /// ([`Self::transition_refs`]) when no subscreens item of the file has that name (a subscreen comes first, as Moqui
    /// walks a path), else a screen path ([`ToKind::ScreenPath`]). None for an expression, a URL with a scheme, or `.`
    /// (this screen). Answers whether it is a transition of this file. A directory subscreen of the transition's name
    /// is not seen here: the file alone does not say it is there.
    fn url_refs(&mut self, node: &MNode, from: &str, url: &str, ref_type: &str) -> bool {
        let url = url.trim();
        if is_plain_name(url) && !self.has_item(node, url) && !self.transitions_named(node, url).is_empty() {
            self.transition_refs(node, from, url, ref_type);
            return true;
        }
        if is_screen_path(url) {
            self.reference(
                from,
                ToKind::ScreenPath,
                url,
                self.info.location,
                ref_type,
                node.line(),
                node.column(),
            );
        }
        false
    }

    /// The root element of the file `node` is in.
    fn root_of(node: &MNode) -> MNode {
        let mut root = node.clone();
        while let Some(parent) = root.parent() {
            root = parent;
        }
        root
    }

    /// Whether this file's `subscreens` has an item named `name`.
    fn has_item(&self, node: &MNode, name: &str) -> bool {
        Self::root_of(node).named_iter("subscreens").any(|subscreens| {
            subscreens
                .named_iter("subscreens-item")
                .any(|item| item.attribute_is("name", name))
        })
    }

    /// The `transition` and `transition-include` elements of this file named `name`.
    fn transitions_named(&self, node: &MNode, name: &str) -> Vec<MNode> {
        Self::root_of(node)
            .child_iter()
            .filter(|child| {
                matches!(child.name().as_str(), "transition" | "transition-include") && child.attribute_is("name", name)
            })
            .collect()
    }

    /// The bindings of a form that submits to the transition `transition`: each field the user fills (not one whose
    /// only widgets are a `header-field` or a `submit`) has one binding by the path the form posts to,
    /// `parameter:screen-path:<this screen>#<path>@in.<field>`, which the resolver makes a binding of for each service
    /// the transition reached passes the request to or maps the field into with a `field-map`
    /// ([`super::resolve::Resolver::path_bindings`]). A transition of this file (`same_screen`) is a path of its name: a
    /// subscreen of that name, which the file alone does not show (a directory subscreen, a conf mount), comes before
    /// it, as Moqui walks the path, and the screens changing walks it again; a field none of its calls takes
    /// ([`request_calls`]) has none, as a subscreen of the name would take it no more.
    fn form_bindings(&mut self, form: &MNode, form_id: &str, transition: &str, same_screen: bool) {
        let transition = transition.trim();
        if !same_screen && !is_screen_path(transition) {
            return;
        }
        // the transition a form posts to: its `post` one, else the one of any method, else the first, as the resolver
        // walks its path (`Method::Post`)
        let calls: Vec<RequestCall> = if same_screen {
            let named = self.transitions_named(form, transition);
            let method_of = |node: &MNode| node.attribute("method").map(|method| method.to_ascii_lowercase());
            let chosen = named
                .iter()
                .find(|node| method_of(node).as_deref() == Some("post"))
                .or_else(|| {
                    named
                        .iter()
                        .find(|node| matches!(method_of(node).as_deref(), None | Some("any")))
                })
                .or_else(|| named.first());
            chosen.map(request_calls).unwrap_or_default()
        } else {
            Vec::new()
        };
        let taken = |name: &str| {
            !same_screen
                || calls
                    .iter()
                    .any(|call| call.passes || call.maps.iter().any(|(from, _)| from == name))
        };
        let path = transition.split(['?', '#']).next().unwrap_or_default();
        let owner = format!("{SCREEN_PATH_OWNER}{}#{path}", self.info.location);
        let Some(form_key) = form_id.strip_prefix("form:") else {
            return;
        };
        for field in form.child_iter().filter(|child| child.name() == "field") {
            let Some(name) = field.attribute("name").filter(|name| !name.is_empty()) else {
                continue;
            };
            if !is_filled(&field) || !taken(&name) {
                continue;
            }
            self.index.bindings.push(BindingRow {
                from: form_id.to_string(),
                to_id: parameter_id(&owner, "in", &name),
                direction: "in".to_string(),
                source_kind: "form-field".to_string(),
                source_text: name.clone(),
                source_id: Some(format!("form-field:{form_key}@{name}")),
                to_path: None,
                origin: self.origin.to_string(),
                origin_hash: self.hash.clone(),
                line: field.line(),
            });
        }
    }

    /// A method-less reference may reach every overload; preserve each edge rather than choosing one.
    fn transition_refs(&mut self, node: &MNode, from: &str, name: &str, ref_type: &str) {
        let method = node.attribute("method").map(|value| value.to_ascii_lowercase());
        let mut methods: Vec<String> = self
            .transitions_named(node, name)
            .iter()
            .map(|child| {
                child
                    .attribute("method")
                    .unwrap_or_else(|| "any".to_string())
                    .to_ascii_lowercase()
            })
            .collect();
        methods.sort();
        methods.dedup();
        if let Some(method) = method {
            let selected = if methods.contains(&method) {
                method
            } else {
                "any".to_string()
            };
            methods.retain(|value| *value == selected);
        }
        if methods.is_empty() {
            methods.push("any".to_string());
        }
        for method in methods {
            self.reference(
                from,
                ToKind::Transition,
                &format!("{name}:{method}"),
                self.info.location,
                ref_type,
                node.line(),
                node.column(),
            );
        }
    }

    /// The references the rules of [`refs::RULES`] find in `node`'s attributes.
    fn attribute_refs(&mut self, node: &MNode, element: &str, from: &str) {
        let mut found = Vec::new();
        node.for_each_attribute(|attribute, value| {
            let Some(rule) = refs::rule_for(element, attribute) else {
                return;
            };
            if !refs::is_literal(value) {
                return;
            }
            let ref_type = match element {
                "extend-entity" | "seca" | "eeca" => "extend",
                "subscreens-item" => "subscreens-item",
                other => other,
            };
            match rule.kind {
                // an extend-entity names its entity with its package
                RefKind::Entity if element == "extend-entity" => found.push((
                    ToKind::Entity,
                    full_entity_name(node).unwrap_or_else(|| value.to_string()),
                    String::new(),
                    ref_type,
                )),
                RefKind::Entity => found.push((ToKind::Entity, value.to_string(), String::new(), ref_type)),
                RefKind::Service => found.push((ToKind::Service, value.to_string(), String::new(), ref_type)),
                RefKind::FindField => {
                    if let Some(entity) = refs::find_entity_of(node).filter(|name| refs::is_literal(name)) {
                        for field in refs::field_names(value) {
                            // a key of a json field (`customFields.severity`) is a reference to the field
                            let field = JsonKey::split(field).map_or(field, |(field, _)| field);
                            found.push((ToKind::Field, field.to_string(), entity.clone(), ref_type));
                        }
                    }
                }
                // an in-parameter of the service called
                RefKind::ServiceParameter => {
                    if let Some(service) = refs::service_of(node).filter(|name| refs::is_literal(name)) {
                        found.push((ToKind::Parameter, value.to_string(), service, ref_type));
                    }
                }
                RefKind::Location if value.contains("://") => {
                    let kind = if element == "subscreens-item" {
                        ToKind::Screen
                    } else {
                        ToKind::Location
                    };
                    found.push((kind, value.to_string(), String::new(), ref_type));
                }
                RefKind::Location => {}
            }
        });
        for (kind, name, scope, ref_type) in found {
            self.reference(from, kind, &name, &scope, ref_type, node.line(), node.column());
        }
    }

    /// The service and entity names in the string literals of a script's calls, with what each call does. A script
    /// file's (`whole_file`) are placed at their line and column; an inline `<script>`'s text is the element's, trimmed,
    /// so its column is not known (0) and its line is as near as that text tells.
    fn script_refs(&mut self, from: &str, text: &str, first_line: u32, origin: &str, whole_file: bool) {
        for ScriptName {
            kind,
            name,
            offset,
            operation,
        } in script_names(text)
        {
            let line = first_line + u32::try_from(text[..offset].matches('\n').count()).unwrap_or(0);
            let line_start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
            let column = if whole_file {
                u32::try_from(text[line_start..offset].chars().count() + 1).unwrap_or(0)
            } else {
                0
            };
            self.reference(from, kind, &name, "", "script", line, column);
            if let Some(last) = self.index.refs.last_mut() {
                last.operation = operation.to_string();
                last.origin = origin.to_string();
            }
        }
    }

    fn script_file(&mut self, text: &str) {
        let location = self.info.location.to_string();
        let id = format!("script:{location}");
        self.artifact(id.clone(), "script", &location, None, String::new(), None);
        self.script_refs(&id, text, 1, self.origin, true);
        // a spec's tags above its features name the scenario steps they cover (plans/archive/Dev-HEMP.md §3.4)
        for (line, refs) in super::hemp::tag_lines(self.info.location, text) {
            for reference in &refs {
                self.tag(&id, reference, line, 1);
            }
        }
    }

    /// The operation of an `entity-create`, `entity-update` or `entity-delete` on a value field of the actions block,
    /// by the entity the field holds (an `entity-make-value`'s or `entity-find-one`'s): set on the make-value's
    /// reference when it has none yet, else a reference of its own at the element. A value field of no known entity
    /// (a parameter, a list's entry) gets none.
    fn value_operations(
        &mut self,
        node: &MNode,
        element: &str,
        from: &str,
        first_ref: usize,
        values: &mut ValueFields,
    ) {
        // a field given another value (an iterate's entry, a set, a find's list) holds no value of a known entity now
        let assigned = match element {
            "iterate" => node.attribute("entry"),
            "set" => node.attribute("field"),
            "entity-find" => node.attribute("list"),
            _ => None,
        };
        if let Some(name) = assigned {
            let (line, column) = actions_block(node);
            values.remove(&(line, column, name));
            return;
        }
        let Some(field) = node.attribute("value-field") else {
            return;
        };
        let (line, column) = actions_block(node);
        let key = (line, column, field);
        match element {
            "entity-make-value" | "entity-find-one" => {
                let Some(entity) = node.attribute("entity-name").filter(|name| refs::is_literal(name)) else {
                    values.remove(&key);
                    return;
                };
                let pending = (element == "entity-make-value")
                    .then(|| {
                        self.index.refs[first_ref..]
                            .iter()
                            .position(|row| row.to_kind == ToKind::Entity)
                            .map(|at| first_ref + at)
                    })
                    .flatten();
                values.insert(key, (entity, pending));
            }
            "entity-create" | "entity-update" | "entity-delete" => {
                let operation = match element {
                    "entity-create" if node.attribute_is("or-update", "true") => "store",
                    "entity-create" => "create",
                    "entity-update" => "update",
                    _ => "delete",
                };
                let Some((entity, pending)) = values.get_mut(&key) else {
                    return;
                };
                match pending.take().and_then(|at| self.index.refs.get_mut(at)) {
                    Some(made) => made.operation = operation.to_string(),
                    None => {
                        let entity = entity.clone();
                        self.reference(from, ToKind::Entity, &entity, "", element, node.line(), node.column());
                        self.last_operation(operation);
                    }
                }
            }
            _ => {}
        }
    }

    /// The binding a `field-map` of a `service-call` makes: what flows into the callee's in-parameter. `value` is a
    /// literal (empty too), or an expression when it has `${`; `from` (or, with neither, the field's own name, which
    /// Moqui reads from the context) is a literal when it is `true`, `false` or `null`, a parameter of the artifact the
    /// call is in when it declares that name, a context value when it is another plain name, else an expression.
    fn field_map_binding(&mut self, node: &MNode, from: &str) {
        let Some(service) = refs::service_of(node).filter(|name| refs::is_literal(name)) else {
            return;
        };
        let Some(name) = node.attribute("field-name").filter(|name| refs::is_literal(name)) else {
            return;
        };
        let (source_kind, source_text, source_id) = match node.attribute("value") {
            Some(value) if !value.contains("${") => ("literal", value, None),
            Some(value) => ("expression", value, None),
            None => {
                let text = node.attribute("from").unwrap_or_else(|| name.clone());
                if matches!(text.trim(), "true" | "false" | "null") {
                    ("literal", text, None)
                } else if is_identifier(&text) {
                    let own = ["in", "path"]
                        .iter()
                        .map(|direction| parameter_id(from, direction, &text))
                        .find(|id| self.index.artifacts.iter().any(|artifact| artifact.id == *id));
                    match own {
                        Some(id) => ("parameter", text, Some(id)),
                        None => ("context", text, None),
                    }
                } else {
                    ("expression", text, None)
                }
            }
        };
        self.index.bindings.push(BindingRow {
            from: from.to_string(),
            to_id: parameter_id(&format!("service:{service}"), "in", &name),
            direction: "in".to_string(),
            source_kind: source_kind.to_string(),
            source_text: source_text.trim().to_string(),
            source_id,
            to_path: None,
            origin: self.origin.to_string(),
            origin_hash: self.hash.clone(),
            line: node.line(),
        });
    }

    fn skill_file(&mut self, text: &str) {
        if !self.info.path.ends_with(".md") {
            return;
        }
        let location = self.info.location.to_string();
        let mut name = String::new();
        let mut summary = String::new();
        if let Some(front) = text
            .strip_prefix("---")
            .and_then(|rest| rest.split_once("\n---"))
            .map(|(front, _)| front)
        {
            for line in front.lines() {
                if let Some(value) = line.strip_prefix("name:") {
                    name = value.trim().trim_matches('"').to_string();
                } else if let Some(value) = line.strip_prefix("description:") {
                    summary = value.trim().trim_matches('"').to_string();
                }
            }
        }
        if name.is_empty() {
            name = location
                .rsplit('/')
                .next()
                .unwrap_or(&location)
                .trim_end_matches(".md")
                .to_string();
        }
        self.artifact(format!("skill:{location}"), "skill", &name, None, summary, None);
    }
}

/// The mark a primary key field's summary ends with (`id, pk`).
pub const PK_MARK: &str = ", pk";

/// The operation a reference makes by how it refers, before what the element around it says
/// (plans/archive/design-dev-aide.md 7.1): a find, a delete by condition, a data file's records (stored), a service call (or the
/// entity-auto operation its name says), the fields a find reads, a script run.
fn default_operation(kind: ToKind, ref_type: &str, name: &str) -> &'static str {
    match (kind, ref_type) {
        (ToKind::Entity, "entity-find" | "entity-find-one" | "entity-find-count" | "document") => "find",
        (ToKind::Entity, "entity-delete-by-condition") => "delete",
        (ToKind::Entity, "data") => "store",
        (ToKind::Service, "service-call" | "rest" | "job" | "document" | "script") => service_operation(name),
        (ToKind::Field, "econdition" | "select-field" | "order-by") => "read",
        (ToKind::Location, "script") => "call",
        _ => "",
    }
}

/// The operation of a call to the service `name`: an entity-auto name's verb (`create#moqui.example.Example` is
/// `create`; the runner's verbs are `create`, `update`, `store` and `delete`), else `call`.
#[must_use]
pub fn service_operation(name: &str) -> &'static str {
    let Some((verb, noun)) = name.split_once('#') else {
        return "call";
    };
    if noun.is_empty() || verb.contains('.') {
        return "call";
    }
    match verb {
        "create" => "create",
        "update" => "update",
        "store" => "store",
        "delete" => "delete",
        _ => "call",
    }
}

/// The position of the actions block `node` is in (`actions`, `pre-actions`, `row-actions`, `always-actions`): a
/// value field is known within its block only. `(0, 0)` outside any.
fn actions_block(node: &MNode) -> (u32, u32) {
    let mut up = node.parent();
    while let Some(ancestor) = up {
        if ancestor.name().ends_with("actions") {
            return (ancestor.line(), ancestor.column());
        }
        up = ancestor.parent();
    }
    (0, 0)
}

/// A plain name (`orderId`), not an expression.
fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

static SERVICE_CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"service\s*\.\s*(?:sync|async|special|job)\s*\(\s*\)\s*\.\s*name\s*\(\s*["'`]([A-Za-z0-9_.#]+)["'`]"#)
        .expect("service call pattern")
});
static ENTITY_CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"entity\s*\.\s*(find|makeValue|makeFind|fastFindOne)\s*\(\s*["'`]([A-Za-z0-9_.]+)["'`]"#)
        .expect("entity call pattern")
});
/// The name a value is assigned to on the line before a call: `v` of `def v = ec.`.
static ASSIGNED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(?:[A-Za-z_][A-Za-z0-9_.]*\.)?\s*$").expect("assignment pattern")
});
/// A write on an entity value: `.create(`, `.update(`, `.store(`, `.createOrUpdate(`, `.delete(`, `.deleteAll(`,
/// `.purge(`.
static VALUE_WRITE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\.\s*(createOrUpdate|create|update|store|deleteAll|purge|delete)\s*\(").expect("value write pattern")
});

/// A service or entity name in a string literal of a script.
#[derive(Debug, PartialEq)]
pub struct ScriptName {
    pub kind: ToKind,
    pub name: String,
    /// The byte offset of the name in the script.
    pub offset: usize,
    /// What the call does ([`RefRow::operation`]): `call` (or an entity-auto verb) for a service; for an entity `find`,
    /// `delete` for a find's `deleteAll()` or `purge()`, and the write made on a `makeValue` (in its chain, or on the name it is
    /// assigned to), else empty.
    pub operation: &'static str,
}

/// The names in the string literals of a script's service and entity calls (`ec.service.sync().name("…")`,
/// `ec.entity.find("…")`, `makeValue("…")`), in the order they come, each with its operation as far as the text
/// shows it: the rest of the call's statement, and for a value assigned to a name the first write on that name.
#[must_use]
pub fn script_names(text: &str) -> Vec<ScriptName> {
    let mut found: Vec<ScriptName> = SERVICE_CALL
        .captures_iter(text)
        .filter_map(|captures| captures.get(1))
        .map(|name| ScriptName {
            kind: ToKind::Service,
            name: name.as_str().to_string(),
            offset: name.start(),
            operation: service_operation(name.as_str()),
        })
        .collect();
    for captures in ENTITY_CALL.captures_iter(text) {
        let (Some(call), Some(name), Some(whole)) = (captures.get(1), captures.get(2), captures.get(0)) else {
            continue;
        };
        let after = &text[whole.end()..];
        let statement = statement_of(after);
        let write = VALUE_WRITE
            .captures(statement)
            .and_then(|write| write.get(1))
            .map(|write| write.as_str());
        let operation = if call.as_str() == "makeValue" {
            let write = write.or_else(|| {
                // `def v = ec.entity.makeValue("…")` then `v.create()`
                let line_start = text[..whole.start()].rfind('\n').map_or(0, |at| at + 1);
                let assigned = ASSIGNED.captures(&text[line_start..whole.start()])?.get(1)?.as_str();
                let on_name = Regex::new(&format!(
                    r"\b{}\s*\.\s*(createOrUpdate|create|update|store|delete)\s*\(",
                    regex::escape(assigned)
                ))
                .ok()?;
                on_name
                    .captures(&after[statement.len()..])
                    .and_then(|write| write.get(1))
                    .map(|write| write.as_str())
            });
            match write {
                Some("create") => "create",
                Some("update") => "update",
                Some("store" | "createOrUpdate") => "store",
                Some("delete" | "deleteAll" | "purge") => "delete",
                _ => "",
            }
        } else if matches!(write, Some("deleteAll" | "purge")) {
            "delete"
        } else {
            "find"
        };
        found.push(ScriptName {
            kind: ToKind::Entity,
            name: name.as_str().to_string(),
            offset: name.start(),
            operation,
        });
    }
    found.sort_by_key(|found| found.offset);
    found
}

/// The rest of a statement from a call on (`after` starts inside the call's parentheses): to its `;`, a blank line, or
/// the next `ec.entity` or `ec.service` call outside any parentheses, at most 400 bytes. An `ec.` in an argument
/// (`set("u", ec.user.userId)`) or in another name (`rec.`, `spec.`) does not end it.
fn statement_of(after: &str) -> &str {
    let mut end = after.len().min(400);
    while !after.is_char_boundary(end) {
        end -= 1;
    }
    let window = &after[..end];
    let bytes = window.as_bytes();
    let mut depth = 1i32;
    for (at, &byte) in bytes.iter().enumerate() {
        match byte {
            b';' => return &window[..at],
            b'\n' if bytes.get(at + 1) == Some(&b'\n') => return &window[..at],
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'e' if depth <= 0 && starts_call(window, at) => return &window[..at],
            _ => {}
        }
    }
    window
}

/// Whether an `ec.entity` or `ec.service` call starts at `at` of `text`: `ec` not the end of a longer name.
fn starts_call(text: &str, at: usize) -> bool {
    if text[..at]
        .chars()
        .next_back()
        .is_some_and(|before| before.is_ascii_alphanumeric() || before == '_' || before == '.')
    {
        return false;
    }
    text[at..]
        .strip_prefix("ec")
        .and_then(|rest| rest.trim_start().strip_prefix('.'))
        .map(str::trim_start)
        .is_some_and(|rest| rest.starts_with("entity") || rest.starts_with("service"))
}

/// The entity whose fields, relationships and indexes the element at `from` declares: an `entity:` or `view-entity`'s, or
/// an `extend-entity:<location>#<entity>`'s.
fn entity_of(from: &str) -> Option<&str> {
    from.strip_prefix("entity:")
        .or_else(|| from.split_once('#').map(|(_, entity)| entity))
        .filter(|entity| !entity.is_empty())
}

/// The key of an ECA rule in its file: its `id`, else its `rule-name` (an EmECA's or gitECA's), else what it runs on
/// and when, with an ordinal from the second rule on the same target and event (`mantle.order.OrderServices.place#Order:post-service`,
/// `mantle.order.OrderHeader:create+update:2`). A rule added or removed elsewhere in the file keeps the others' keys.
fn eca_key(node: &MNode, element: &str, counts: &mut std::collections::BTreeMap<String, u32>) -> String {
    if let Some(key) = node
        .attribute("id")
        .or_else(|| node.attribute("rule-name"))
        .filter(|key| !key.is_empty())
    {
        return key;
    }
    let target = match element {
        "seca" => format!(
            "{}:{}",
            node.attribute("service").unwrap_or_default(),
            node.attribute("when").unwrap_or_default()
        ),
        "eeca" => {
            let events: Vec<&str> = [
                ("on-create", "create"),
                ("on-update", "update"),
                ("on-delete", "delete"),
                ("on-find-one", "find-one"),
                ("on-find-list", "find-list"),
                ("on-find-iterator", "find-iterator"),
                ("on-find-count", "find-count"),
            ]
            .into_iter()
            .filter(|(attribute, _)| node.attribute_is(attribute, "true"))
            .map(|(_, event)| event)
            .collect();
            format!("{}:{}", node.attribute("entity").unwrap_or_default(), events.join("+"))
        }
        "giteca" => node.attribute("event").unwrap_or_default(),
        _ => String::new(),
    };
    let ordinal = counts.entry(format!("{element} {target}")).or_insert(0);
    *ordinal += 1;
    if *ordinal == 1 {
        target
    } else {
        format!("{target}:{ordinal}")
    }
}

/// A form field's widget and title: the first widget of its `default-field` (else its first `conditional-field`, else
/// its `header-field`), and the title that field gives.
fn form_field_summary(node: &MNode) -> String {
    let Some(field) = node
        .first_named("default-field")
        .or_else(|| node.first_named("conditional-field"))
        .or_else(|| node.first_named("header-field"))
    else {
        return String::new();
    };
    let widget = field.child_iter().next().map(|child| child.name()).unwrap_or_default();
    match field.attribute("title").filter(|title| !title.is_empty()) {
        Some(title) if widget.is_empty() => format!("title {title}"),
        Some(title) => format!("{widget}, title {title}"),
        None => widget,
    }
}

/// The name a data file's element gives, as the loader reads it: without a namespace prefix, `-` for `#`
/// (`Owner-mantle.party.PartyRole` is the relationship `Owner#mantle.party.PartyRole`).
fn data_element_key(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).replace('-', "#")
}

/// The id of a data record: `record:<entity full name>:<primary key values>`, the values in the order of the entity's
/// primary key fields, comma separated, with `%` and `,` in a value written `%25` and `%2C`.
#[must_use]
pub fn record_id(entity: &str, values: &[String]) -> String {
    let values: Vec<String> = values
        .iter()
        .map(|value| value.replace('%', "%25").replace(',', "%2C"))
        .collect();
    format!("record:{entity}:{}", values.join(","))
}

/// Whether a screen element is a widget a `screen-extend` may anchor to by its `name` or `id`: inside `widgets` (or
/// `fail-widgets`), and not a form's own field or column.
fn in_widgets(node: &MNode) -> bool {
    let mut up = node.parent();
    while let Some(ancestor) = up {
        let name = ancestor.name();
        match name.as_str() {
            "form-single" | "form-list" | "actions" | "condition" => return false,
            "widgets" | "fail-widgets" => return true,
            _ => {}
        }
        up = ancestor.parent();
    }
    false
}

/// A URL that is a transition's name of the same screen: no path, no scheme, no expression.
fn is_plain_name(url: &str) -> bool {
    !url.is_empty()
        && refs::is_literal(url)
        && url
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        && url != "."
}

/// A URL that is a screen path ([`ToKind::ScreenPath`]): no expression, no scheme (`https:`, `mailto:`), not `.`
/// alone (the screen it is written in), not only a query or fragment (`?a=1`, `#top`). A sparse path (`//Commons/X`)
/// is one.
fn is_screen_path(url: &str) -> bool {
    !url.is_empty()
        && url != "."
        && !url.starts_with(['#', '?'])
        && refs::is_literal(url)
        && !url.split(['/', '?', '#']).next().unwrap_or_default().contains(':')
}

/// A service a transition calls, with whether it is passed the request's parameters and the `field-map`s that map a
/// request parameter by its name (`from`) to one of the service's (`field-name`).
struct RequestCall {
    service: String,
    passes: bool,
    maps: Vec<(String, String)>,
}

/// The services a transition calls that the request's parameters can reach: its `service-call` (passed them with no
/// `in-map`, `in-map="true"` or `in-map="context"`), and each `service-call` of its `actions` with `in-map="true"` or
/// `in-map="context"`; each with its `field-map`s from a plain name. A call with an `in-map` of its own is kept for its
/// field-maps.
fn request_calls(transition: &MNode) -> Vec<RequestCall> {
    let call_of = |call: &MNode, direct: bool| -> Option<RequestCall> {
        let service = call
            .attribute("name")
            .filter(|name| refs::is_literal(name) && !name.is_empty())?;
        let passes = match call.attribute("in-map").as_deref().map(str::trim) {
            None => direct,
            Some("true" | "context") => true,
            Some(_) => false,
        };
        let maps = call
            .named_iter("field-map")
            .filter_map(|map| {
                let parameter = map.attribute("field-name").filter(|name| !name.is_empty())?;
                let from = map.attribute("from").unwrap_or_else(|| parameter.clone());
                let from = from.trim().to_string();
                is_identifier(&from).then_some((from, parameter))
            })
            .collect();
        Some(RequestCall { service, passes, maps })
    };
    let mut calls: Vec<RequestCall> = transition
        .named_iter("service-call")
        .filter_map(|call| call_of(&call, true))
        .collect();
    for actions in transition.named_iter("actions") {
        let mut stack: Vec<MNode> = actions.child_iter().collect();
        while let Some(node) = stack.pop() {
            if node.name() == "service-call" {
                calls.extend(call_of(&node, false).filter(|call| call.passes));
            } else {
                stack.extend(node.child_iter());
            }
        }
    }
    calls
}

/// A transition's summary: `calls <service>` for its `service-call`, `own in-map` when that call takes none of the
/// request's parameters, and `request to <service>` for each service of its actions the request reaches
/// ([`request_calls`], read back by [`super::resolve::request_services`]).
fn transition_summary(transition: &MNode) -> String {
    let mut parts: Vec<String> = Vec::new();
    let direct = transition
        .first_named("service-call")
        .and_then(|call| call.attribute("name"));
    let calls = request_calls(transition);
    let mut direct_passes = false;
    // a service named by an expression is none the summary can name
    if let Some(service) = direct.filter(|service| refs::is_literal(service) && !service.is_empty()) {
        parts.push(format!("{CALLS_MARK}{service}"));
        direct_passes = calls.first().is_some_and(|call| call.service == service && call.passes);
        if !direct_passes {
            parts.push(OWN_IN_MAP_MARK.to_string());
        }
    }
    for (at, call) in calls.iter().enumerate() {
        if call.passes && !(at == 0 && direct_passes) {
            parts.push(format!("{REQUEST_MARK}{}", call.service));
        }
    }
    parts.join(", ")
}

/// The marks of a service's `auto-parameters` (in its in-parameters and out-parameters, and one inside a `<parameter>`,
/// whose fields are that Map's entries) and `implements` ([`ArtifactRow::marks`]). One whose entity or service is an
/// expression is left out.
fn service_marks(service: &MNode) -> Vec<String> {
    let mut marks = Vec::new();
    for (list, direction) in [("in-parameters", "in"), ("out-parameters", "out")] {
        if let Some(parameters) = service.first_named(list) {
            auto_parameter_marks(&parameters, direction, None, &mut marks);
        }
    }
    for implements in service.named_iter("implements") {
        let Some(name) = implements.attribute("service").filter(|name| refs::is_literal(name)) else {
            continue;
        };
        let required = match implements.attribute("required").as_deref() {
            Some(value) if value.eq_ignore_ascii_case("true") => "true",
            Some(value) if value.eq_ignore_ascii_case("false") => "false",
            _ => "-",
        };
        marks.push(format!("implements {name} {required}"));
    }
    marks
}

/// The `auto-parameters` marks of the parameters in `parameters` (a service's in-parameters or out-parameters, or a
/// `<parameter>` whose dotted name is `parent`): `auto-parameters <direction> <entity> <include> <required> <excludes>
/// <before>`, and for one nested in a parameter `<parent> <declared>` after them (the entries the parameter declares),
/// its names dotted.
fn auto_parameter_marks(parameters: &MNode, direction: &str, parent: Option<&str>, marks: &mut Vec<String>) {
    let dotted = |name: &str| parent.map_or_else(|| name.to_string(), |parent| format!("{parent}.{name}"));
    let declared: Vec<String> = parameters
        .named_iter("parameter")
        .filter_map(|child| child.attribute("name").filter(|name| is_mark_word(name)))
        .map(|name| dotted(&name))
        .collect();
    // the parameters written before each auto-parameters, which its fields merge into as Moqui merges them in order
    let mut before: Vec<String> = Vec::new();
    for auto in parameters.child_iter() {
        if auto.has_name("parameter") {
            if let Some(name) = auto.attribute("name").filter(|name| is_mark_word(name)) {
                let name = dotted(&name);
                auto_parameter_marks(&auto, direction, Some(&name), marks);
                before.push(name);
            }
            continue;
        }
        if !auto.has_name("auto-parameters") {
            continue;
        }
        let entity = auto.attribute("entity-name").filter(|name| !name.trim().is_empty());
        if entity.as_deref().is_some_and(|name| !refs::is_literal(name)) {
            continue;
        }
        let include = match auto.attribute("include").as_deref() {
            Some("pk") => "pk",
            Some("nonpk") => "nonpk",
            _ => "all",
        };
        let excludes: Vec<String> = auto
            .named_iter("exclude")
            .filter_map(|exclude| exclude.attribute("field-name"))
            .collect();
        let mut mark = format!(
            "auto-parameters {direction} {} {include} {} {} {}",
            entity.as_deref().unwrap_or("-"),
            auto.attribute_is("required", "true"),
            mark_list(&excludes),
            mark_list(&before)
        );
        if let Some(parent) = parent {
            mark.push_str(&format!(" {parent} {}", mark_list(&declared)));
        }
        marks.push(mark);
    }
}

/// The marks of a view entity ([`ArtifactRow::marks`]): each `member-entity` (`member <entity-alias> <entity>`), each
/// `member-relationship` (`member-rel <entity-alias> <join-from-alias> <relationship>`, its entity the relationship's
/// related one, as moqui-db's `resolve_members` takes it) and each `alias-all` (`alias-all <entity-alias> <prefix, - for
/// none> <excludes>`), in the order written. A member named by an expression is left out: its aliases get no key and
/// type, and an `alias-all` of it none.
fn view_marks(view: &MNode) -> Vec<String> {
    let mut marks = Vec::new();
    for child in view.child_iter() {
        match child.name().as_str() {
            "member-relationship" => {
                let word = |name: &str| child.attribute(name).filter(|value| is_mark_word(value));
                if let (Some(alias), Some(from), Some(relationship)) =
                    (word("entity-alias"), word("join-from-alias"), word("relationship"))
                {
                    marks.push(format!("member-rel {alias} {from} {relationship}"));
                }
            }
            "member-entity" => {
                let (Some(alias), Some(entity)) = (
                    child.attribute("entity-alias").filter(|alias| is_mark_word(alias)),
                    child
                        .attribute("entity-name")
                        .filter(|name| is_mark_word(name) && refs::is_literal(name)),
                ) else {
                    continue;
                };
                marks.push(format!("member {alias} {entity}"));
            }
            "alias-all" => {
                let Some(alias) = child.attribute("entity-alias").filter(|alias| is_mark_word(alias)) else {
                    continue;
                };
                let prefix = child
                    .attribute("prefix")
                    .filter(|prefix| is_mark_word(prefix))
                    .unwrap_or_else(|| "-".to_string());
                let excludes: Vec<String> = child
                    .named_iter("exclude")
                    .filter_map(|exclude| exclude.attribute("field"))
                    .filter(|field| is_mark_word(field))
                    .collect();
                marks.push(format!("alias-all {alias} {prefix} {}", mark_list(&excludes)));
            }
            _ => {}
        }
    }
    marks
}

/// The mark of a view entity's `alias` ([`ArtifactRow::marks`]): `alias <entity-alias> <field> <type>`, each `-` when it
/// is not written; a `complex-alias` or `case` alias reads no one member field, so its entity alias is `-`.
fn alias_mark(alias: &MNode) -> String {
    let word = |name: &str| {
        alias
            .attribute(name)
            .filter(|value| is_mark_word(value))
            .unwrap_or_else(|| "-".to_string())
    };
    let computed = alias.first_named("complex-alias").is_some() || alias.first_named("case").is_some();
    let entity_alias = if computed {
        "-".to_string()
    } else {
        word("entity-alias")
    };
    format!("alias {entity_alias} {} {}", word("field"), word("type"))
}

/// Whether `text` can be a word of a mark: not empty, no space and no `,` or `;`.
fn is_mark_word(text: &str) -> bool {
    !text.is_empty() && !text.contains([' ', ',', ';'])
}

/// The marks of a form's `auto-fields-entity`, `auto-fields-service` and `extends` ([`ArtifactRow::marks`]); its transition's
/// is added by the caller. A `DbForm` it extends, and an entity or service named by an expression, are left out.
fn form_marks(form: &MNode) -> Vec<String> {
    let mut marks = Vec::new();
    for child in form.child_iter() {
        let (element, name_attribute, exclude_attribute, include, field_type) = match child.name().as_str() {
            "auto-fields-entity" => ("auto-fields-entity", "entity-name", "field-name", "all", "find-display"),
            "auto-fields-service" => ("auto-fields-service", "service-name", "parameter-name", "in", "edit"),
            _ => continue,
        };
        let Some(name) = child.attribute(name_attribute).filter(|name| refs::is_literal(name)) else {
            continue;
        };
        let include = child
            .attribute("include")
            .filter(|text| !text.trim().is_empty())
            .unwrap_or_else(|| include.to_string());
        let field_type = child
            .attribute("field-type")
            .filter(|text| !text.trim().is_empty())
            .unwrap_or_else(|| field_type.to_string());
        let excludes: Vec<String> = child
            .named_iter("exclude")
            .filter_map(|exclude| exclude.attribute(exclude_attribute))
            .collect();
        marks.push(format!(
            "{element} {} {} {} {}",
            name.trim(),
            include.trim(),
            field_type.trim(),
            mark_list(&excludes)
        ));
    }
    if let Some(extends) = form.attribute("extends").filter(|extends| refs::is_literal(extends)) {
        let extends = extends.trim();
        if !extends.starts_with("moqui.screen.form.DbForm#") && !extends.starts_with("DbForm#") {
            marks.push(format!("extends {extends}"));
        }
    }
    let given = form_given(form);
    if !given.is_empty() {
        marks.push(format!("given {}", mark_list(&given)));
    }
    if form.attribute_is("pass-through-parameters", "true") {
        marks.push("pass-through".to_string());
    }
    marks
}

/// The parameters a form posts that are no field of it: the ids of the rows selected, for a form in a form-list's
/// `row-selection` (its `parameter`, else its `id-field`), and its `hidden-parameters` (each `parameter` and each key of
/// a `parameter-map`).
fn form_given(form: &MNode) -> Vec<String> {
    static MAP_KEY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[\[{,]\s*([A-Za-z_][A-Za-z0-9_]*)\s*:").expect("a valid parameter-map key pattern")
    });
    let mut given: Vec<String> = Vec::new();
    let mut up = form.parent();
    while let Some(ancestor) = up {
        if ancestor.has_name("row-selection") {
            let name = ancestor
                .attribute("parameter")
                .or_else(|| ancestor.attribute("id-field"))
                .filter(|name| !name.trim().is_empty());
            given.extend(name.map(|name| name.trim().to_string()));
            break;
        }
        if matches!(ancestor.name().as_str(), "form-list" | "screen" | "widgets") {
            break;
        }
        up = ancestor.parent();
    }
    for hidden in form.named_iter("hidden-parameters") {
        given.extend(
            hidden
                .named_iter("parameter")
                .filter_map(|parameter| parameter.attribute("name")),
        );
        if let Some(map) = hidden.attribute("parameter-map") {
            given.extend(MAP_KEY.captures_iter(&map).map(|key| key[1].to_string()));
        }
    }
    given.retain(|name| !name.contains([' ', ',', ';']));
    given.sort();
    given.dedup();
    given
}

/// The screen location and form name a form's `extends` names, `location#form` or a form of the screen at `location`;
/// none for a `DbForm` or an expression.
#[must_use]
pub fn extended_form(extends: &str, location: &str) -> Option<(String, String)> {
    let extends = extends.trim();
    if !refs::is_literal(extends) || extends.starts_with("moqui.screen.form.DbForm#") || extends.starts_with("DbForm#")
    {
        return None;
    }
    match extends.split_once('#') {
        Some((base, form)) if !form.is_empty() => Some((base.to_string(), form.to_string())),
        Some(_) => None,
        None => Some((location.to_string(), extends.to_string())),
    }
}

/// The marks of the services a transition passes the request to, or maps request parameters into, each with whether
/// it takes the request and its `field-map`s ([`request_calls`], [`MARKS_OPEN`]); and `service-call <service>` for its
/// own `service-call`, whose parameters are the transition's ([`super::resolve::Resolver::expand`]).
fn call_marks(transition: &MNode) -> Vec<String> {
    let direct = transition
        .first_named("service-call")
        .and_then(|call| call.attribute("name"))
        .map(|service| service.trim().to_string())
        .filter(|service| refs::is_literal(service) && !service.is_empty() && !service.contains(' '))
        .map(|service| format!("service-call {service}"));
    request_calls(transition)
        .into_iter()
        .map(|call| {
            let maps: Vec<String> = call.maps.iter().map(|(from, to)| format!("{from}={to}")).collect();
            format!(
                "call {} {} {}",
                call.service,
                if call.passes { "y" } else { "n" },
                mark_list(&maps)
            )
        })
        .chain(direct)
        .collect()
}

/// Whether a form field is one the user fills: a widget in its `default-field` or a `conditional-field` that is not
/// a `submit`. One with only a `header-field`, or only submit buttons, is not.
fn is_filled(field: &MNode) -> bool {
    field
        .child_iter()
        .filter(|child| matches!(child.name().as_str(), "default-field" | "conditional-field"))
        .flat_map(|child| child.child_iter().collect::<Vec<_>>())
        .any(|widget| widget.name() != "submit")
}

/// The first sentence of a `description` child, at most 160 characters.
fn description(node: &MNode) -> Option<String> {
    let text = node.first_named("description")?.text()?;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let first = text.split(". ").next().unwrap_or(&text).trim_end_matches('.');
    (!first.is_empty()).then(|| first.chars().take(160).collect())
}

/// `package.entity-name` of an `entity`, `view-entity` or `extend-entity` element.
fn full_entity_name(node: &MNode) -> Option<String> {
    let name = node.attribute("entity-name").filter(|name| !name.is_empty())?;
    Some(match node.attribute("package").filter(|package| !package.is_empty()) {
        Some(package) if !name.contains('.') => format!("{package}.{name}"),
        _ => name,
    })
}

/// The dotted prefix of the services in a service file at `location`: its path under `service/` without `.xml`.
fn service_prefix(location: &str) -> String {
    location
        .split_once("/service/")
        .map(|(_, rest)| rest.strip_suffix(".xml").unwrap_or(rest).replace('/', "."))
        .unwrap_or_default()
}

/// The REST route through resources and variable `id` segments, including enclosing path parameters.
fn rest_path(node: &MNode) -> String {
    let mut parts = Vec::new();
    let mut current = Some(node.clone());
    while let Some(node) = current {
        match node.name().as_str() {
            "resource" => parts.push(node.attribute("name").unwrap_or_default()),
            "id" => parts.push(format!("{{{}}}", node.attribute("name").unwrap_or_default())),
            _ => {}
        }
        current = node.parent();
    }
    parts.reverse();
    format!("/{}", parts.join("/"))
}

/// The base screen a `screen-extend` file at `location` extends: `component://<its path under screen-extend/>`.
#[must_use]
pub fn extended_location(location: &str) -> String {
    location
        .split_once("/screen-extend/")
        .map(|(_, rest)| format!("component://{rest}"))
        .unwrap_or_default()
}

/// The short name of an artifact: an entity's or a service's last segment (`OrderHeader`, `place#Order`), a file's
/// name, a field's own name.
#[must_use]
pub fn short_of(kind: &str, name: &str) -> String {
    match kind {
        "entity" | "view-entity" | "extend-entity" | "field" | "parameter" => {
            name.rsplit('.').next().unwrap_or(name).to_string()
        }
        // `title#` and the related entity's last segment: `Owner#Party`
        "relationship" => {
            let key = name.rsplit_once('@').map_or(name, |(_, key)| key);
            match key.split_once('#') {
                Some((title, related)) => format!("{title}#{}", related.rsplit('.').next().unwrap_or(related)),
                None => key.rsplit('.').next().unwrap_or(key).to_string(),
            }
        }
        "index" | "view-member" | "form-field" => name.rsplit_once('@').map_or(name, |(_, own)| own).to_string(),
        // the primary key values
        "record" => name.split_once(':').map_or(name, |(_, values)| values).to_string(),
        "service" => match name.split_once('#') {
            Some((head, noun)) => format!("{}#{noun}", head.rsplit('.').next().unwrap_or(head)),
            None => name.rsplit('.').next().unwrap_or(name).to_string(),
        },
        "screen" | "screen-extend" | "data" | "script" => name
            .rsplit('/')
            .next()
            .unwrap_or(name)
            .split('.')
            .next()
            .unwrap_or(name)
            .to_string(),
        // a HEMP item's id, a HEMP file's name (`my-site:story/FulfilOrder#a7k2`), a tagged file's name
        super::hemp::FILE_KIND => name.rsplit('/').next().unwrap_or(name).to_string(),
        _ if super::hemp::is_hemp_kind(kind) => match name.rsplit_once('#') {
            Some((_, id)) => id.to_string(),
            None => name.rsplit(['/', ':']).next().unwrap_or(name).to_string(),
        },
        _ => name.to_string(),
    }
}

/// The search key of a name (the index keeps its short name's): its segments, split at dots, `#`, slashes and lower to upper case changes, lower case
/// and space separated (`OrderHeader` is `order header`).
#[must_use]
pub fn search_key(name: &str) -> String {
    let mut key = String::with_capacity(name.len() + 8);
    let mut previous_lower = false;
    for ch in name.chars() {
        if ch.is_alphanumeric() {
            if !key.is_empty() && !key.ends_with(' ') && ch.is_uppercase() && previous_lower {
                key.push(' ');
            }
            key.extend(ch.to_lowercase());
            previous_lower = ch.is_lowercase() || ch.is_ascii_digit();
        } else {
            if !key.is_empty() && !key.ends_with(' ') {
                key.push(' ');
            }
            previous_lower = false;
        }
    }
    key.trim_end().to_string()
}

/// The segments of a search text, lower case: `OrdHdr` is `ord`, `hdr`; `place#Order` is `place`, `order`.
#[must_use]
pub fn query_segments(text: &str) -> Vec<String> {
    search_key(text).split_whitespace().map(str::to_string).collect()
}

/// How well a name's search key matches a query's segments: each segment, in order, matches a later segment of the
/// key as a prefix (better) or as an abbreviation starting with its first letter (`hdr` in `header`). `None` when it
/// does not match. Lower is better.
#[must_use]
pub fn match_score(key: &str, query: &[String]) -> Option<u32> {
    let segments: Vec<&str> = key.split_whitespace().collect();
    let mut at = 0;
    let mut score = 0u32;
    for wanted in query {
        let mut found = false;
        while at < segments.len() {
            let segment = segments[at];
            at += 1;
            if segment == wanted {
                found = true;
                break;
            }
            if segment.starts_with(wanted.as_str()) {
                score += 1;
                found = true;
                break;
            }
            if is_abbreviation(wanted, segment) {
                score += 3;
                found = true;
                break;
            }
            score += 2;
        }
        if !found {
            return None;
        }
    }
    Some(score + u32::try_from(segments.len().saturating_sub(at)).unwrap_or(0))
}

fn is_abbreviation(wanted: &str, segment: &str) -> bool {
    let mut chars = segment.chars();
    let mut wanted_chars = wanted.chars();
    match (wanted_chars.next(), chars.next()) {
        (Some(first), Some(segment_first)) if first == segment_first => {}
        _ => return false,
    }
    for ch in wanted_chars {
        if !chars.any(|candidate| candidate == ch) {
            return false;
        }
    }
    true
}

#[cfg(test)]
#[path = "extract_tests.rs"]
mod tests;
