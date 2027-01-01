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

//! `source` (plans/archive/design-dev-aide.md 13.2, READ): a file's lines (a range, or the element of an artifact the index
//! names), its outline (the elements to a depth, with their lines and naming attributes), and its git status, with
//! whether it is the site's or upstream; a directory's entries; with `grep` the lines of a file, or of the files under a
//! directory, that hold a text; with nothing named, the roots. Files are confined to the Workspace's roots as the
//! editor's are. An answer fits the model's result cap, and `more` says where to read on.

use moqui_devkit::index;
use moqui_lib::xml_edit::{Doc, Kind};
use moqui_llm::run::context::TurnContext;
use moqui_llm::tools::format::{cut, ToolError};
use moqui_llm::tools::schema::{object, Property};
use moqui_llm::tools::{caps, title, AgentTool, Classification, ToolOutcome, ToolPolicy, ToolSpec};
use serde_json::{json, Value as Json};

use super::agents_file::{self, reads_files};
use super::{arg, file, named_roots, not_read, redirected, session_context, NamedFile};
use crate::roots::RootKind;
use crate::tier::Tier;
use crate::workspace::{self, Context, Search};

/// Lines one answer gives at most.
const MAX_LINES: usize = 400;
/// The most lines shown around a grep match.
const MAX_CONTEXT: usize = 5;
/// Room in the result cap for what an answer says besides its lines.
const AROUND: usize = 600;
/// The longest line of a search across files, which is there to find the place.
const FOUND_LINE: usize = 240;

pub struct SourceTool(ToolSpec);

impl Default for SourceTool {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            "source",
            "Read a workspace file: lines (from, to), or the whole element of an artifact (artifact: an id from the \
             artifact tool), with line numbers; grep gives the lines with a text instead, outline=true its elements. A \
             folder lists its files, and with grep searches them. Says whether a file is the site's or upstream, and \
             its git status.",
            object(&[
                Property::optional("file", "string", "component://<component>/<path>, or root:path; a file or a folder (root: is its top); none lists the roots"),
                Property::optional("artifact", "string", "An artifact id: its element's lines"),
                Property::optional("from", "integer", "First line, 1-based (with grep or a folder, first result)"),
                Property::optional("to", "integer", "Last line"),
                Property::optional("grep", "string", "Only lines with this text, case ignored"),
                Property::optional("context", "integer", "Lines around each grep match in a file, 5 max"),
                Property::optional("outline", "boolean", "The elements and their lines, not the text"),
            ]),
            Classification::Read,
        )
        .needs(&[caps::DEV]);
        spec.mcp = true;
        Self(spec)
    }
}

impl AgentTool for SourceTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn workspace_document(
        &self,
        user: &str,
        conversation: &str,
        selection: &Json,
    ) -> Option<moqui_core::document::Source> {
        use std::io::Read;
        let context = super::context_in(conversation, user, Tier::View).ok()?;
        let root = selection["rootId"].as_str()?;
        let path = selection["path"].as_str()?;
        if root.contains([':', '/', '\\']) || root.trim() != root || path.starts_with(['/', '\\']) || path.contains(':')
        {
            return None;
        }
        // Apply the same worktree redirection and exclusions as source. Do not read a special file.
        let named = file(&context, &format!("{root}:{path}")).ok()?;
        if !named.path.is_file() {
            return None;
        }
        let name = named.path.file_name()?.to_str()?.to_string();
        let mut bytes = Vec::new();
        const MAX: u64 = 16 * 1024 * 1024;
        std::fs::File::open(named.path)
            .ok()?
            .take(MAX + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() > MAX as usize {
            return None;
        }
        let mime = if std::str::from_utf8(&bytes).is_ok() && !bytes.contains(&0) {
            "text/plain"
        } else {
            "application/octet-stream"
        }
        .to_string();
        let version = moqui_core::resource::blob::blob_id(&bytes);
        Some(moqui_core::document::Source {
            name,
            mime,
            version,
            bytes,
            ..Default::default()
        })
    }

    fn title(&self, args: &Json) -> Option<String> {
        let number = |key: &str| args.get(key).and_then(Json::as_u64);
        let place = arg(args, "artifact")
            .map(title::artifact)
            .or_else(|| arg(args, "file").map(title::path));
        if let Some(grep) = arg(args, "grep") {
            let place = place.map(|place| format!(" in {place}")).unwrap_or_default();
            return Some(format!("grep \"{grep}\"{place}"));
        }
        let Some(place) = place else {
            return Some("roots".to_string());
        };
        if args.get("outline").and_then(Json::as_bool) == Some(true) {
            return Some(format!("outline {place}"));
        }
        Some(match (number("from"), number("to")) {
            (Some(from), Some(to)) => format!("{place} {from}-{to}"),
            (Some(from), None) => format!("{place} from {from}"),
            (None, Some(to)) => format!("{place} 1-{to}"),
            (None, None) => place,
        })
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        match run(ctx, &args) {
            Ok(answer) => super::json(&answer).with_brief(brief_of(&answer)),
            Err(error) => error.outcome(),
        }
    }
}

/// How much an answer has: its lines, matches, entries, elements or roots.
fn brief_of(answer: &Json) -> Option<String> {
    let number = |key: &str| answer[key].as_u64().and_then(|number| usize::try_from(number).ok());
    let listed = |key: &str| answer[key].as_array().map(Vec::len);
    if let Some(matches) = number("matches") {
        return Some(match matches {
            1 => "1 match".to_string(),
            matches => format!("{matches} matches"),
        });
    }
    if let Some(entries) = number("entries") {
        return Some(match entries {
            1 => "1 entry".to_string(),
            entries => format!("{entries} entries"),
        });
    }
    if let Some(lines) = listed("outline") {
        // a page of one, or the note that the text is not XML, says no number of elements
        let whole = answer["more"].is_null() && answer["outline"][0].as_str().is_some_and(|line| line.contains('<'));
        return whole.then(|| title::counted(lines, "element"));
    }
    if let (Some(from), Some(to)) = (number("from"), number("to")) {
        return Some(title::counted((to + 1).saturating_sub(from), "line"));
    }
    listed("roots").map(|roots| title::counted(roots, "root"))
}

fn run(ctx: &TurnContext<'_>, args: &Json) -> Result<Json, ToolError> {
    let context = session_context(ctx, Tier::View)?;
    let number = |key: &str| {
        args.get(key)
            .and_then(Json::as_u64)
            .and_then(|number| usize::try_from(number).ok())
    };
    let cap = ctx.spill.result_cap;
    let from = number("from").unwrap_or(1).max(1);
    let to = number("to");
    let grep = arg(args, "grep");
    // an artifact names its file and its first line
    let (named, artifact_line) = match arg(args, "artifact") {
        Some(id) => {
            let artifact = index::named(&context.factory, id)
                .map_err(|err| ToolError::new("index", err.to_string()))?
                .ok_or_else(|| ToolError::new("not_found", format!("No artifact is named {id}.")))?;
            (artifact.path.clone(), Some(artifact.line))
        }
        None => match arg(args, "file") {
            Some(named) => (named.to_string(), None),
            None => return Ok(roots(&context)),
        },
    };
    let named = file(&context, &named)?;
    if named.path.is_dir() {
        return match grep {
            Some(grep) => search(&context, &named, grep, from, to, cap),
            None => directory(&context, &named, from, to, cap),
        };
    }
    let conversation = ctx.run.map(|run| run.conversation_id.as_str());
    read(&context, &named, args, artifact_line, conversation, cap)
}

/// A file's answer: its lines (a range, or an artifact's element at `artifact_line`), its outline, or its lines with a
/// grep's text, as `args` asks, within `cap` characters; with what the conversation `conversation` was not told of the
/// `AGENTS.md` above it.
fn read(
    context: &Context,
    named: &NamedFile<'_>,
    args: &Json,
    artifact_line: Option<u32>,
    conversation: Option<&str>,
    cap: usize,
) -> Result<Json, ToolError> {
    let number = |key: &str| {
        args.get(key)
            .and_then(Json::as_u64)
            .and_then(|number| usize::try_from(number).ok())
    };
    let from = number("from").unwrap_or(1).max(1);
    let to = number("to");
    let grep = arg(args, "grep");
    let text = std::fs::read_to_string(&named.path).map_err(|err| not_read(context, named, &err))?;
    // an AGENTS.md that is not its owner's is the repository's authors' text, each page of it marked; one in a folder the
    // conversation was not told of is named with the answer
    let authors = is_authors(context, named.root, &named.relative, &text);
    let nested =
        conversation.and_then(|conversation| agents_file::nested(context, conversation, named.root, &named.relative));
    let site = named.root.side_of(&named.relative);
    let status = git_status(context, named.root, &named.relative);
    let line_count = text.lines().count();
    let mut out = json!({
        "file": named.shown, "side": site,
        "lines": line_count, "status": status,
    });
    if let Some(grep) = grep {
        let around = number("context").unwrap_or(0).min(MAX_CONTEXT);
        let (matches, found) = grep_lines(&text, grep, around);
        out["matches"] = json!(matches);
        Page::of(&found, from, to, cap).put(&mut out, "results");
        return Ok(with_nested(marked(out, authors), nested));
    }
    if args.get("outline").and_then(Json::as_bool).unwrap_or(false) {
        let lines = outline(&text, 4);
        let page = Page::of(&lines, from, to, cap);
        out["outline"] = json!(page.lines);
        if let Some(more) = page.more("lines of the outline") {
            out["more"] = json!(more);
        }
        return Ok(with_nested(marked(out, authors), nested));
    }
    let (from, to) = match artifact_line {
        Some(line) => {
            let (first, last) = element_lines(&text, line as usize).unwrap_or((line as usize, line as usize));
            (first, Some(last))
        }
        None => (from, to.map(|to| to.max(from))),
    };
    let numbered: Vec<String> = text
        .lines()
        .enumerate()
        .map(|(index, line)| format!("{:>5}  {line}", index + 1))
        .collect();
    Page::of(&numbered, from, to, cap).put(&mut out, "lines");
    Ok(with_nested(marked(out, authors), nested))
}

/// Whether a file's text `read` is the repository's authors' and not its owner's instructions: an `AGENTS.md` whose root's
/// are not followed, or that is not the text committed at the head of the main tree.
fn is_authors(context: &Context, root: &crate::roots::Root, relative: &str, read: &str) -> bool {
    agents_file::is_agents_file(relative) && !agents_file::is_owners(context, root, relative, read)
}

/// An answer whose text is the repository's authors' ([`is_authors`]): what it shows of the file, each page or each grep's,
/// is marked as theirs, and the answer says so.
fn marked(mut out: Json, authors: bool) -> Json {
    if !authors {
        return out;
    }
    for key in ["text", "outline"] {
        let shown = match &out[key] {
            Json::String(text) => text.clone(),
            Json::Array(lines) => lines.iter().filter_map(Json::as_str).collect::<Vec<_>>().join("\n"),
            _ => continue,
        };
        out[key] = json!(moqui_llm::prompt::untrusted("repository authors", &shown));
    }
    out["untrusted"] = json!(agents_file::UNTRUSTED);
    out
}

/// `out` with the note of the `AGENTS.md` files that a call reached and the conversation was not told of.
fn with_nested(mut out: Json, nested: Option<String>) -> Json {
    if let Some(nested) = nested {
        out["agentsFiles"] = json!(nested);
    }
    out
}

/// The lines of one answer: as many of the lines asked for as fit it.
struct Page {
    lines: Vec<String>,
    /// The 1-based number of the first and of the last line given (`from - 1` for none).
    from: usize,
    to: usize,
    /// The last line asked for.
    end: usize,
}

impl Page {
    /// Lines `from` to `to` (the last when none is given) of `lines`, at most [`MAX_LINES`] and what fits `cap`
    /// characters of JSON (0 is no cap), one line at least.
    fn of(lines: &[String], from: usize, to: Option<usize>, cap: usize) -> Self {
        let end = to.unwrap_or(lines.len()).min(lines.len());
        let room = if cap == 0 {
            usize::MAX
        } else {
            cap.saturating_sub(AROUND).max(cap / 2)
        };
        let mut used = 0;
        let mut kept = Vec::new();
        for line in lines.iter().take(end).skip(from - 1).take(MAX_LINES) {
            // as the answer writes it: the escapes, and the line break's own
            let size = json!(line).to_string().chars().count();
            if used + size > room {
                if kept.is_empty() {
                    kept.push(cut(line, room / 2));
                }
                break;
            }
            used += size;
            kept.push(line.clone());
        }
        Self {
            from,
            to: from + kept.len() - 1,
            lines: kept,
            end,
        }
    }

    /// What is left of the lines asked for, and how to read on.
    fn more(&self, what: &str) -> Option<String> {
        (self.to < self.end).then(|| {
            format!(
                "{what} {} to {} not shown: ask again with from={}",
                self.to + 1,
                self.end,
                self.to + 1
            )
        })
    }

    fn put(&self, out: &mut Json, what: &str) {
        out["from"] = json!(self.from);
        out["to"] = json!(self.to);
        out["text"] = json!(self.lines.join("\n"));
        if let Some(more) = self.more(what) {
            out["more"] = json!(more);
        }
    }
}

/// The roots this session may read, as `file` names them.
fn roots(context: &Context) -> Json {
    let roots: Vec<Json> = named_roots(context)
        .map(|root| {
            let components: Vec<&str> = root
                .components
                .iter()
                .map(|component| component.name.as_str())
                .collect();
            json!({"file": format!("{}:", root.id), "label": root.label, "components": components})
        })
        .collect();
    json!({"roots": roots, "next": "name a file or a folder as root:path or component://<component>/<path>"})
}

/// The most folders at the top of a root that a worker's task names.
const TOP_FOLDERS: usize = 16;

/// The roots a worker reads, as `source` with nothing named answers them and with the folders at the top of each: in the
/// first message of a worker of Dev Assist, which would else guess how a file of its task is named.
struct Placed;

impl moqui_llm::tools::tasks::TaskAdds for Placed {
    fn adds(
        &self,
        _ctx: &TurnContext<'_>,
        _worker_id: &str,
    ) -> Result<Option<moqui_llm::tools::tasks::Added>, ToolError> {
        Ok(None)
    }

    /// Only for a worker that reads files, and with nothing when the roots cannot be read: they are an aid.
    fn starts(
        &self,
        ctx: &TurnContext<'_>,
        worker_id: &str,
    ) -> Result<Option<moqui_llm::tools::tasks::Added>, ToolError> {
        if !ctx.caps.has(caps::DEV) {
            return Ok(None);
        }
        let context = match session_context(ctx, Tier::View) {
            Ok(context) => context,
            Err(error) => {
                tracing::warn!(
                    "the roots for a task of {worker_id} could not be read: {}",
                    error.instruction
                );
                return Ok(None);
            }
        };
        match ToolPolicy::load(&context.facade, worker_id) {
            Ok(policy) if reads_files(&policy) => {}
            Ok(_) => return Ok(None),
            Err(error) => {
                tracing::error!("the tool rules of {worker_id} could not be read for its task's roots: {error}");
                return Ok(None);
            }
        }
        let roots: Vec<RootTold> = named_roots(&context)
            .map(|root| RootTold {
                id: root.id.clone(),
                folders: top_folders(&context, redirected(&context, root)),
                components: root.components.iter().map(|component| component.name.clone()).collect(),
            })
            .collect();
        Ok((!roots.is_empty()).then(|| moqui_llm::tools::tasks::Added {
            text: told(&roots),
            said: String::new(),
        }))
    }
}

moqui_llm::submit_task_adds!(&Placed);

/// A root as a worker's task names it.
struct RootTold {
    id: String,
    folders: Vec<String>,
    components: Vec<String>,
}

/// The folders at the top of `root` that the tools open, not the hidden ones, by name, at most [`TOP_FOLDERS`] and `…`
/// for more.
fn top_folders(context: &Context, root: &crate::roots::Root) -> Vec<String> {
    let mut folders: Vec<String> = std::fs::read_dir(&root.path)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| !name.starts_with('.') && context.resolve(root, name).is_ok())
                .collect()
        })
        .unwrap_or_default();
    folders.sort();
    if folders.len() > TOP_FOLDERS {
        folders.truncate(TOP_FOLDERS);
        folders.push("…".to_string());
    }
    folders
}

/// The roots in a worker's task.
fn told(roots: &[RootTold]) -> String {
    let example = roots
        .iter()
        .find_map(|root| Some(format!(" ({}:{}/…)", root.id, root.folders.first()?)))
        .unwrap_or_default();
    let mut text = format!(
        "Where you read: the Workspace's roots, each with the folders at its top. Name a file as root:path{example}, or one \
         of a loaded component as component://<component>/<path>."
    );
    for root in roots {
        let folders: Vec<String> = root
            .folders
            .iter()
            .map(|name| {
                if name == "…" {
                    name.clone()
                } else {
                    format!("{name}/")
                }
            })
            .collect();
        text.push_str(&format!("\n- {}: {}", root.id, folders.join(" ")));
        if !root.components.is_empty() {
            text.push_str(&format!(" (components {})", root.components.join(", ")));
        }
    }
    text
}

/// `root:path` of a directory.
fn directory_name(named: &NamedFile<'_>) -> String {
    format!("{}:{}", named.root.id, named.relative)
}

/// A directory's entries, folders first with a `/`, each with its git status letter when it has one.
fn directory(
    context: &Context,
    named: &NamedFile<'_>,
    from: usize,
    to: Option<usize>,
    cap: usize,
) -> Result<Json, ToolError> {
    let entries = workspace::directory_entries(&context.git(), named.root, &named.relative, &named.path)
        .map_err(|err| ToolError::new("not_read", err.to_string()))?;
    let lines: Vec<String> = entries
        .iter()
        .map(|entry| {
            let slash = if entry["dir"] == true { "/" } else { "" };
            let status = match entry["status"].as_str() {
                Some(status) if !status.is_empty() => format!(" ({status})"),
                _ if entry["ignored"] == true => " (ignored)".to_string(),
                _ => String::new(),
            };
            format!("{}{slash}{status}", entry["name"].as_str().unwrap_or_default())
        })
        .collect();
    let mut out = json!({"folder": directory_name(named), "entries": lines.len()});
    Page::of(&lines, from, to, cap).put(&mut out, "entries");
    Ok(out)
}

/// The lines under a directory that hold `query`, as `path:line: text` with the path from the root, found as the
/// Workspace's Search in files finds them.
fn search(
    context: &Context,
    named: &NamedFile<'_>,
    query: &str,
    from: usize,
    to: Option<usize>,
    cap: usize,
) -> Result<Json, ToolError> {
    if query.len() > crate::replace::MAX_QUERY_BYTES {
        return Err(ToolError::new("bad_grep", "The text to find is too long."));
    }
    let prefix = if named.relative.is_empty() {
        String::new()
    } else {
        format!("{}/", named.relative.trim_end_matches('/'))
    };
    let (found, truncated) = workspace::search_root(
        context,
        named.root,
        &Search {
            query,
            regex: false,
            case: false,
            filter: &prefix,
        },
    )
    .map_err(|err| ToolError::new("not_searched", err.to_string()))?;
    let lines: Vec<String> = found
        .iter()
        // a plain root's filter is part of a path, not its start
        .filter(|hit| hit["path"].as_str().is_some_and(|path| path.starts_with(&prefix)))
        .map(|hit| {
            format!(
                "{}:{}: {}",
                hit["path"].as_str().unwrap_or_default(),
                hit["line"],
                cut(hit["text"].as_str().unwrap_or_default().trim(), FOUND_LINE)
            )
        })
        .collect();
    let mut out =
        json!({"folder": directory_name(named), "root": format!("{}:", named.root.id), "matches": lines.len()});
    if truncated {
        out["truncated"] = json!("there are more matches: search a folder further down, or a longer text");
    }
    Page::of(&lines, from, to, cap).put(&mut out, "results");
    // a match in an AGENTS.md that is not its owner's marks the page
    let authors = found.iter().filter_map(|hit| hit["path"].as_str()).any(|path| {
        agents_file::is_agents_file(path)
            && context
                .resolve(named.root, path)
                .ok()
                .and_then(|resolved| std::fs::read_to_string(resolved.path).ok())
                .is_none_or(|read| is_authors(context, named.root, path, &read))
    });
    Ok(marked(out, authors))
}

/// How many lines of `text` hold `grep` (case ignored), and those lines with `around` lines on each side, numbered from
/// 1: `  12  ` as any line of a file is, `  12> ` the match itself when lines around it are shown.
fn grep_lines(text: &str, grep: &str, around: usize) -> (usize, Vec<String>) {
    let wanted = grep.to_lowercase();
    let lines: Vec<&str> = text.lines().collect();
    let matches: Vec<usize> = (0..lines.len())
        .filter(|at| lines[*at].to_lowercase().contains(&wanted))
        .collect();
    let mut out = Vec::new();
    let mut next = 0;
    for at in &matches {
        let from = at.saturating_sub(around).max(next);
        if around > 0 && next > 0 && from > next {
            out.push("--".to_string());
        }
        for (line, text) in lines.iter().enumerate().take(at + around + 1).skip(from) {
            let mark = if around > 0 && matches.binary_search(&line).is_ok() {
                '>'
            } else {
                ' '
            };
            out.push(format!("{:>5}{mark} {text}", line + 1));
            next = line + 1;
        }
    }
    (matches.len(), out)
}

/// The git status letter of a file, or "" when unchanged or not in a repository.
fn git_status(context: &crate::workspace::Context, root: &crate::roots::Root, relative: &str) -> String {
    if root.kind != RootKind::Git {
        return "not versioned".into();
    }
    context
        .git()
        .status(&root.path, &["--", relative])
        .map(|status| {
            status
                .entries
                .first()
                .map(|entry| entry.letter().to_string())
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

/// The 1-based lines of the element that starts on `line`.
fn element_lines(text: &str, line: usize) -> Option<(usize, usize)> {
    let doc = Doc::parse(text).ok()?;
    let line_of = |offset: usize| text[..offset].matches('\n').count() + 1;
    doc.nodes
        .iter()
        .filter(|node| node.kind == Kind::Element)
        .find(|node| line_of(node.span.start) == line)
        .map(|node| (line, line_of(node.span.end.saturating_sub(1))))
}

/// The elements of an XML text to `depth`, each with its line and its naming attributes.
pub(crate) fn outline(text: &str, depth: usize) -> Vec<String> {
    let Ok(doc) = Doc::parse(text) else {
        return vec!["(the file does not parse as XML)".into()];
    };
    let line_of = |offset: usize| text[..offset].matches('\n').count() + 1;
    let mut lines = Vec::new();
    let mut stack: Vec<(usize, usize)> = doc.root().map(|root| vec![(root, 0)]).unwrap_or_default();
    while let Some((index, level)) = stack.pop() {
        let mut label = format!(
            "{:>5}  {}<{}",
            line_of(doc.nodes[index].span.start),
            "  ".repeat(level),
            doc.name(index)
        );
        for key in [
            "name",
            "entity-name",
            "package",
            "verb",
            "noun",
            "id",
            "service",
            "entity",
            "location",
            "field-name",
            "related",
        ] {
            if let Some(value) = doc.attr(index, key) {
                label.push_str(&format!(" {key}=\"{value}\""));
            }
        }
        label.push('>');
        lines.push(label);
        if level + 1 < depth {
            let children: Vec<usize> = doc.elements(index).collect();
            for child in children.into_iter().rev() {
                stack.push((child, level + 1));
            }
        }
        if lines.len() >= MAX_LINES {
            lines.push("…".into());
            break;
        }
    }
    lines
}

moqui_llm::submit_tool!(SourceTool);

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;
