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

//! `artifact` (plans/archive/design-dev-aide.md 13.2, READ): `find`, `describe`, `refs`, `at` and `trace` over the
//! artifact index. `trace` is the HEMP trace (plans/archive/Dev-HEMP.md §3.5): from code to the designs and activities
//! it was built for, or from a requirement or design to its code, its name looked up exactly. An
//! answer gives each artifact's id, kind, name, location and line, its component and whether that component is the
//! site's, developed here (in a root Settings marks so: changed in place) or upstream (D17), and the site components
//! by name (`siteComponents`), so the model knows where an extension goes.
//!
//! With `project`, the same answers are about another Moqui project on the server's machine (a Java Moqui checkout,
//! an MR Moqui clone or runtime, [`moqui_devkit::project`]): read into memory on first use and kept fresh with its
//! files, no restart. Its artifacts have no side (it is not this Workspace's), and the answer names the project.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_devkit::autodoc::source::{DbSource, MemorySource};
use moqui_devkit::hemp::trace::{self as hemp_trace, Toward, Trace};
use moqui_devkit::index::{self, ArtifactRow, At, Direction, Lookup, RefEntry};
use moqui_devkit::project::cache::{self as projects, ProjectIndex};
use moqui_llm::run::context::TurnContext;
use moqui_llm::tools::format::ToolError;
use moqui_llm::tools::schema::{object, Property};
use moqui_llm::tools::{caps, title, AgentTool, Classification, ToolOutcome, ToolSpec};
use serde_json::{json, Value as Json};

use super::{arg, list_arg, session_context};
use crate::roots;
use crate::tier::Tier;
use crate::workspace::Context;

pub struct ArtifactTool(ToolSpec);

/// The `project` argument's description, the same in each tool that takes it.
pub(crate) const PROJECT_ARG: &str =
    "Another Moqui project on the server's machine, by its absolute directory: a Java \
     Moqui checkout (framework/src/main/java or groovy beside runtime/), an MR Moqui clone or an MR Moqui runtime. \
     Left out: this server's own runtime";

/// The `projectLayout` argument of the artifact and check tools.
pub(crate) const PROJECT_LAYOUT_ARG: &str =
    "java: read the project as a Java Moqui checkout whatever its sources; left out, its layout is found from its \
     marker paths";

impl Default for ArtifactTool {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            "artifact",
            "The Moqui artifact index: find artifacts by name (find), describe one with its file, line and extensions \
             (describe: an entity's fields, a service's parameters, a screen's transitions and forms), list what uses \
             it or what it uses (refs, of one reference type with refType), name what is at a line of a file (at), or \
             trace an artifact through its HEMP links (trace: from code to the designs, activities and stories it was \
             built for, or from a story, activity or design to the screens, services and tagged files built for it; \
             ask it before changing an artifact). Ids look like \
             entity:mantle.order.OrderHeader, service:a.B.verb#Noun, screen:component://..., form:<screen>#Name, and \
             a HEMP item activity:<component>:story/<Name>#<id> or <component>:story/<Name>#<id>. \
             Answers name the site components (siteComponents), where extensions go. With project, about another \
             Moqui project's artifacts.",
            object(&[
                Property::required("action", "string", "find, describe, refs, at or trace"),
                Property::optional(
                    "text",
                    "string",
                    "find: a name, camel case or segments (OrdHdr, place#Order)",
                ),
                Property::optional(
                    "id",
                    "string",
                    "describe, refs: an artifact id, or a name; trace: an artifact id or a HEMP reference with its \
                     component (looked up exactly: a near name answers candidates, not a trace)",
                ),
                Property::optional("direction", "string", "refs: in (what uses it, the default) or out"),
                Property::optional(
                    "kinds",
                    "string",
                    "find, refs: kinds, comma separated (entity, service, screen, form, field ...)",
                ),
                Property::optional(
                    "refType",
                    "string",
                    "refs: only references of this type (entity-find, service-call, hemp-designs), or of the types a \
                     prefix ending in - starts (hemp- for every HEMP link)",
                ),
                Property::optional(
                    "file",
                    "string",
                    "at: component://<component>/<path>; refs and trace with no id: a file, for every artifact it \
                     defines (with project, an absolute path in it works too)",
                ),
                Property::optional(
                    "toward",
                    "string",
                    "trace: requirements (from code to its designs, activities, stories and requirements) or \
                     implementation (from a requirement, story, activity or design to what is built for it); left \
                     out, implementation from a HEMP item or file and requirements from anything else",
                ),
                Property::optional(
                    "limit",
                    "integer",
                    "trace: the most artifacts it holds (default 500); past it the answer says truncated",
                ),
                Property::optional("line", "integer", "at: the line"),
                Property::optional("word", "string", "at: the name on the line"),
                Property::optional("project", "string", PROJECT_ARG),
                Property::optional("projectLayout", "string", PROJECT_LAYOUT_ARG),
            ]),
            Classification::Read,
        )
        .needs(&[caps::DEV]);
        spec.mcp = true;
        Self(spec)
    }
}

/// An artifact for the model: its location in place of the file's path, and which side of the line it is on.
pub(crate) fn shown(context: &Context, artifact: &ArtifactRow) -> Json {
    let side = roots::locate(&context.roots, Path::new(&artifact.path))
        .map_or("upstream", |(root, relative)| root.side_of(&relative));
    let location = super::location_of(context, Path::new(&artifact.path)).unwrap_or_else(|| artifact.path.clone());
    let mut out = json!({
        "id": artifact.id, "kind": artifact.kind, "name": artifact.name, "component": artifact.component,
        "file": location, "line": artifact.line, "side": side,
    });
    if !artifact.summary.is_empty() {
        out["summary"] = json!(artifact.summary);
    }
    out
}

impl AgentTool for ArtifactTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        let action = arg(args, "action")?;
        let line = args.get("line").and_then(Json::as_u64);
        let mut title = match (arg(args, "text"), arg(args, "id"), arg(args, "file"), line) {
            (Some(text), ..) => format!("{action} \"{text}\""),
            (_, Some(id), ..) => format!("{action} {}", title::artifact(id)),
            (_, _, Some(file), Some(line)) => format!("{action} {}:{line}", title::path(file)),
            (_, _, Some(file), None) => format!("{action} {}", title::path(file)),
            _ => action.to_string(),
        };
        if let Some(project) = arg(args, "project") {
            title.push_str(&format!(" in {}", title::file_name(project)));
        }
        Some(title)
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        match run(ctx, &args) {
            Ok(answer) => super::json(&answer).with_brief(brief_of(&answer)),
            Err(error) => error.outcome(),
        }
    }
}

/// The project a call names (`project`), or none for the server's own runtime. With `model`, a project whose entity or
/// service files changed is booted again first (for the checks and a service's parameters).
pub(crate) fn project_of(context: &Context, args: &Json, model: bool) -> Result<Option<Arc<ProjectIndex>>, ToolError> {
    let Some(named) = arg(args, "project") else {
        return Ok(None);
    };
    let java = arg(args, "projectLayout") == Some("java");
    projects::requested(named, java, &context.factory, model).map_err(|err| ToolError::new("project", err.to_string()))
}

/// `{root, layout}` of a project, as the answers about it name it.
pub(crate) fn project_json(project: &ProjectIndex) -> Json {
    json!({"root": project.project.root.display().to_string(), "layout": project.project.layout.as_str()})
}

/// Where the answers come from: the server's own index (its database rows), or another project's in memory.
enum Source<'a> {
    Own(&'a Context),
    Project(Arc<ProjectIndex>),
}

fn failed(err: moqui_lib::error::Error) -> ToolError {
    ToolError::new("index", err.to_string())
}

impl Source<'_> {
    fn find(&self, text: &str, kinds: &[String], limit: usize) -> Result<Vec<ArtifactRow>, ToolError> {
        match self {
            Self::Own(context) => index::find(&context.factory, text, kinds, &[], limit).map_err(failed),
            Self::Project(project) => Ok(project.find(text, kinds, &[], limit)),
        }
    }

    fn named(&self, id: &str) -> Result<ArtifactRow, ToolError> {
        let found = match self {
            Self::Own(context) => index::named(&context.factory, id).map_err(failed)?,
            Self::Project(project) => project.named(id),
        };
        found.ok_or_else(|| {
            let near: Vec<String> = self
                .find(id, &[], 5)
                .unwrap_or_default()
                .into_iter()
                .map(|artifact| artifact.id)
                .collect();
            ToolError::new("not_found", format!("No artifact is named {id}.")).did_you_mean(near)
        })
    }

    fn refs(
        &self,
        id: &str,
        direction: Direction,
        kinds: &[String],
        ref_type: &str,
    ) -> Result<Vec<RefEntry>, ToolError> {
        match self {
            Self::Own(context) => index::refs_typed(&context.factory, id, direction, kinds, ref_type).map_err(failed),
            Self::Project(project) => Ok(project.refs(id, direction, kinds, ref_type)),
        }
    }

    /// The artifact `name` spells exactly, or the candidates to offer.
    fn lookup(&self, name: &str) -> Result<Lookup, ToolError> {
        match self {
            Self::Own(context) => index::lookup(&context.factory, name).map_err(failed),
            Self::Project(project) => Ok(project.lookup(name)),
        }
    }

    /// The HEMP trace from the artifacts `starts`, over the rows or the project's memory index.
    fn trace(&self, starts: &[&str], toward: Toward, limit: usize) -> Result<Option<Trace>, ToolError> {
        match self {
            Self::Own(context) => {
                hemp_trace::trace_from(&DbSource::new(Arc::clone(&context.factory)), starts, toward, limit)
                    .map_err(failed)
            }
            Self::Project(project) => project
                .with_index(|index| hemp_trace::trace_from(&MemorySource::new(index), starts, toward, limit))
                .map_err(failed),
        }
    }

    fn children(&self, id: &str) -> Result<Vec<ArtifactRow>, ToolError> {
        match self {
            Self::Own(context) => index::children(&context.factory, id).map_err(failed),
            Self::Project(project) => Ok(project.children(id)),
        }
    }

    fn at(&self, path: &Path, line: u32, word: &str) -> Result<Option<At>, ToolError> {
        let path = path.display().to_string();
        match self {
            Self::Own(context) => index::at(&context.factory, &path, line, word).map_err(failed),
            Self::Project(project) => Ok(project.at(&path, line, word)),
        }
    }

    fn in_file(&self, path: &Path) -> Result<Vec<ArtifactRow>, ToolError> {
        match self {
            Self::Own(context) => index::in_file(&context.factory, &path.display().to_string()).map_err(failed),
            Self::Project(project) => Ok(project.in_file(path)),
        }
    }

    /// The file a call names (`file`): a Workspace file, or one in a component of the project.
    fn file(&self, named: &str) -> Result<PathBuf, ToolError> {
        match self {
            Self::Own(context) => super::file(context, named).map(|file| file.path),
            Self::Project(project) => project_file(project, named),
        }
    }

    fn location(&self, path: &str) -> String {
        let found = match self {
            Self::Own(context) => super::location_of(context, Path::new(path)),
            Self::Project(project) => project.location_of(Path::new(path)),
        };
        found.unwrap_or_else(|| path.to_string())
    }

    fn shown(&self, artifact: &ArtifactRow) -> Json {
        match self {
            Self::Own(context) => shown(context, artifact),
            Self::Project(_) => {
                let mut out = json!({
                    "id": artifact.id, "kind": artifact.kind, "name": artifact.name, "component": artifact.component,
                    "file": self.location(&artifact.path), "line": artifact.line,
                });
                if !artifact.summary.is_empty() {
                    out["summary"] = json!(artifact.summary);
                }
                out
            }
        }
    }

    /// A service's in and out parameters, from the service definitions of the server or of the project.
    fn parameters(&self, name: &str) -> Option<Json> {
        match self {
            Self::Own(_) => moqui_core::service::define::find(name).map(|def| projects::parameters_of(&def)),
            Self::Project(project) => project.service_parameters(name),
        }
    }
}

/// The file `named` (`component://<component>/<path>` or an absolute path) in a component of `project`.
pub(crate) fn project_file(project: &ProjectIndex, named: &str) -> Result<PathBuf, ToolError> {
    project.file(named).ok_or_else(|| {
        ToolError::new(
            "no_file",
            format!(
                "{named} is in no component of {}: name it as component://<component>/<path> or an absolute path in \
                 one.",
                project.project.root.display()
            ),
        )
    })
}

/// How many artifacts a find found, or uses a refs has.
fn brief_of(answer: &Json) -> Option<String> {
    if let Some(count) = answer["count"].as_u64() {
        return Some(title::counted(usize::try_from(count).ok()?, "reference"));
    }
    let found = answer["artifacts"].as_array()?;
    Some(format!("{} found", found.len()))
}

fn run(ctx: &TurnContext<'_>, args: &Json) -> Result<Json, ToolError> {
    let context = session_context(ctx, Tier::View)?;
    let action = arg(args, "action").unwrap_or("find");
    let project = project_of(&context, args, action == "describe")?;
    let named_project = project.as_deref().map(project_json);
    let source = match project {
        Some(project) => Source::Project(project),
        None => Source::Own(&context),
    };
    let mut answer = answer(&source, action, args)?;
    let sites = match named_project {
        Some(_) => None,
        None => Some((context.settings.site_components.clone(), super::loaded_names(&context))),
    };
    finish(&mut answer, named_project, sites);
    Ok(answer)
}

/// An answer with what it is about: another project's name, or for this Workspace's artifacts where an extension of an
/// upstream one goes (`sites`: the site components of Settings and the loaded components).
fn finish(answer: &mut Json, named_project: Option<Json>, sites: Option<(Vec<String>, Vec<String>)>) {
    let Some(out) = answer.as_object_mut() else {
        return;
    };
    if let Some(named) = named_project {
        out.insert("project".to_string(), named);
    }
    if let Some((sites, loaded)) = sites {
        super::sites_into(&sites, &loaded, out);
    }
}

fn answer(source: &Source<'_>, action: &str, args: &Json) -> Result<Json, ToolError> {
    match action {
        "find" => {
            let text = arg(args, "text").ok_or_else(|| ToolError::new("no_text", "find needs text: a name."))?;
            let found = source.find(text, &list_arg(args, "kinds"), 20)?;
            Ok(json!({"artifacts": found.iter().map(|artifact| source.shown(artifact)).collect::<Vec<_>>()}))
        }
        "describe" => describe(source, arg(args, "id").or_else(|| arg(args, "text")).unwrap_or("")),
        "refs" => refs(source, args),
        "trace" => trace(source, args),
        "at" => {
            let file = source.file(arg(args, "file").unwrap_or(""))?;
            let line = args.get("line").and_then(Json::as_u64).unwrap_or(0);
            let found = source.at(&file, u32::try_from(line).unwrap_or(0), arg(args, "word").unwrap_or(""))?;
            Ok(match found {
                Some((reference, artifact)) => json!({
                    "reference": reference.map(|entry| json!({"how": entry.ref_type, "names": entry.to_name, "resolved": entry.resolved})),
                    "artifact": artifact.map(|artifact| source.shown(&artifact)),
                }),
                None => json!({"artifact": null}),
            })
        }
        other => Err(ToolError::new(
            "bad_action",
            format!("{other}: the action is find, describe, refs, at or trace."),
        )),
    }
}

fn describe(source: &Source<'_>, id: &str) -> Result<Json, ToolError> {
    let artifact = source.named(id)?;
    let users = source.refs(&artifact.id, Direction::In, &[], "")?;
    let uses = source.refs(&artifact.id, Direction::Out, &[], "")?;
    let extensions: Vec<Json> = users
        .iter()
        .filter(|entry| entry.ref_type == "extend" || entry.ref_type == "anchor")
        .filter_map(|entry| entry.other.as_ref().map(|other| source.shown(other)))
        .collect();
    // an entity's fields with their types (and which component adds each), a screen's transitions and forms
    let parts: Vec<Json> = source
        .children(&artifact.id)?
        .iter()
        .filter(|child| child.kind != "anchor")
        .map(|child| {
            let mut part = json!({"kind": child.kind, "name": child.short_name, "line": child.line});
            if !child.summary.is_empty() {
                part["summary"] = json!(child.summary);
            }
            if child.component != artifact.component {
                part["component"] = json!(child.component);
            }
            part
        })
        .collect();
    let mut out = source.shown(&artifact);
    out["usedBy"] = json!(users.len());
    out["uses"] = json!(uses.len());
    out["extensions"] = json!(extensions);
    if !parts.is_empty() {
        out["parts"] = json!(parts);
    }
    // a service's in and out parameters, as its definition has them (with what implements and extends add)
    if artifact.kind == "service" {
        if let Some(parameters) = source.parameters(&artifact.name) {
            out["parameters"] = parameters;
        }
    }
    Ok(out)
}

/// The references a `refs` answer lists at most; `count` is all of them and `truncated` says when there were more.
const REFS_LIMIT: usize = 200;

/// `refs` of an artifact (`id`), or of every artifact a file defines (`file` with no `id`), of the reference types
/// `refType` when given.
fn refs(source: &Source<'_>, args: &Json) -> Result<Json, ToolError> {
    let direction = Direction::parse(arg(args, "direction").unwrap_or("in"));
    let kinds = list_arg(args, "kinds");
    let ref_type = arg(args, "refType").unwrap_or("").trim();
    if let Some(problem) = index::type_filter_problem(ref_type) {
        return Err(ToolError::new("bad_ref_type", problem));
    }
    let (named, targets) = match (arg(args, "id").or_else(|| arg(args, "text")), arg(args, "file")) {
        (None, Some(file)) => {
            let path = source.file(file)?;
            let shown = source.location(&path.display().to_string());
            let defined: Vec<String> = source.in_file(&path)?.into_iter().map(|artifact| artifact.id).collect();
            if defined.is_empty() {
                return Err(ToolError::new(
                    "not_found",
                    format!("{shown} defines no artifact in the index."),
                ));
            }
            (shown, defined)
        }
        (id, _) => {
            let artifact = source.named(id.unwrap_or(""))?;
            (artifact.id.clone(), vec![artifact.id])
        }
    };
    let mut found = Vec::new();
    for target in &targets {
        found.extend(source.refs(target, direction, &kinds, ref_type)?);
    }
    let rows: Vec<Json> = found
        .iter()
        .take(REFS_LIMIT)
        .map(|entry| {
            let mut row = json!({"how": entry.ref_type, "file": source.location(&entry.path), "line": entry.line});
            match &entry.other {
                Some(other) => row["artifact"] = source.shown(other),
                None => {
                    row["name"] = json!(if direction == Direction::In {
                        entry.from.clone()
                    } else {
                        entry.to_name.clone()
                    });
                }
            }
            if entry.calls > 0 {
                row["calls"] = json!(entry.calls);
            }
            if !entry.resolved {
                row["unresolved"] = json!(true);
            }
            row
        })
        .collect();
    let mut out = json!({"artifact": named, "direction": if direction == Direction::In { "in" } else { "out" },
        "count": found.len(), "truncated": found.len() > REFS_LIMIT, "refs": rows});
    if !ref_type.is_empty() {
        out["refType"] = json!(ref_type);
    }
    if targets.first() != Some(&named) {
        out["artifacts"] = json!(targets);
    }
    Ok(out)
}

/// The artifacts a file defines (`file`, or an `id` that is a `component://` location of one), empty for anything else.
fn file_starts(source: &Source<'_>, named: &str) -> Result<Vec<ArtifactRow>, ToolError> {
    let path = source.file(named)?;
    source.in_file(&path)
}

/// `trace`: the HEMP trace from an artifact (`id` or `text`, looked up exactly) or from every artifact a file defines
/// (`file`), `toward` requirements or implementation (by default by the start's kind, [`Toward::from_kind`]), at most
/// `limit` artifacts. A name that is no artifact's id answers `not_found` with the candidates, never the trace of the
/// nearest match. Each file is named by its location.
fn trace(source: &Source<'_>, args: &Json) -> Result<Json, ToolError> {
    let toward = match arg(args, "toward").map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => Some(Toward::parse(text).ok_or_else(|| {
            ToolError::new(
                "bad_toward",
                format!("{text}: toward is requirements or implementation."),
            )
        })?),
        None => None,
    };
    let limit = args
        .get("limit")
        .and_then(Json::as_u64)
        .and_then(|limit| usize::try_from(limit).ok())
        .unwrap_or(hemp_trace::DEFAULT_LIMIT)
        .clamp(1, TRACE_LIMIT);
    let starts = match (arg(args, "id").or_else(|| arg(args, "text")), arg(args, "file")) {
        (None, Some(file)) => {
            let found = file_starts(source, file)?;
            if found.is_empty() {
                return Err(ToolError::new(
                    "not_found",
                    format!("{file} defines no artifact in the index."),
                ));
            }
            found
        }
        (id, _) => {
            let id = id.unwrap_or("").trim();
            let in_file = if id.starts_with("component://") {
                file_starts(source, id).unwrap_or_default()
            } else {
                Vec::new()
            };
            if in_file.is_empty() {
                match source.lookup(id)? {
                    Lookup::Found { artifact } => vec![*artifact],
                    Lookup::Missing { candidates } => {
                        return Err(ToolError::new(
                            "not_found",
                            format!("No artifact has the id {id}: a trace starts only from an exact id or reference."),
                        )
                        .did_you_mean(candidates.into_iter().map(|artifact| artifact.id).collect()));
                    }
                }
            } else {
                in_file
            }
        }
    };
    let Some(first) = starts.first() else {
        return Err(ToolError::new("not_found", "Nothing to trace from."));
    };
    let toward = toward.unwrap_or_else(|| Toward::from_kind(&first.kind));
    let ids: Vec<&str> = starts.iter().map(|artifact| artifact.id.as_str()).collect();
    let Some(mut found) = source.trace(&ids, toward, limit)? else {
        return Err(ToolError::new(
            "not_found",
            format!("No artifact has the id {}.", ids.join(", ")),
        ));
    };
    found.map_paths(|path| source.location(path));
    serde_json::to_value(&found).map_err(|err| ToolError::new("index", err.to_string()))
}

/// The most artifacts a `trace` answer holds.
const TRACE_LIMIT: usize = 2000;

moqui_llm::submit_tool!(ArtifactTool);

#[cfg(test)]
mod tests {
    use super::*;

    /// An answer about this Workspace's artifacts names the loaded site components; one about another project does
    /// not (they are not its).
    #[test]
    fn an_answer_names_the_site_components_of_this_workspace() {
        let own = |sites: &[&str]| {
            let mut answer = json!({"artifacts": []});
            let sites = sites.iter().map(|name| (*name).to_string()).collect();
            finish(
                &mut answer,
                None,
                Some((sites, vec!["framework".to_string(), "example".to_string()])),
            );
            answer
        };
        assert_eq!(
            own(&["example"]),
            json!({"artifacts": [], "siteComponents": ["example"]})
        );
        assert!(own(&[])["siteNote"].is_string());
        let mut other = json!({"artifacts": []});
        finish(&mut other, Some(json!({"root": "/p", "layout": "java"})), None);
        assert_eq!(
            other,
            json!({"artifacts": [], "project": {"root": "/p", "layout": "java"}})
        );
    }
}
