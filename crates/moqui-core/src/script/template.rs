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

//! The fancy template dialect: `if`, `list` and `assign` tags plus `${expr}`, compiled to one
//! JavaScript function and cached.
//!
//! The trusted renderer runs that function on the script runtime with the live context. The
//! locked-down renderer runs it in a separate quickjs-oxide runtime that holds nothing but the plain
//! snapshot of a map, `format`, `localize` and `t` (a theme's own texts by key). Tags are listed in Templating in
//! `plans/archive/Architecture-Proposal.md`. Every template also has `raw(v)` (output as is), `html(v)` (HTML escaped
//! once) and `cssString(v)` (a quoted CSS string that cannot end a `<style>` element, for `@page` margin boxes).

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::object::{data_entries, Value};
use moqui_lib::sync::lock;

use crate::context::{Error, ExecutionContextFactory};

const MAX_COMPILED: usize = 4096;
/// The longest template source, in bytes, that is compiled: twice what a theme's template may be with its snippets.
const MAX_SOURCE_BYTES: usize = 2 * 1024 * 1024;
/// The most bytes each map of [`CompiledCache`] keeps, sources and compiled texts together, and the most bytes of file
/// texts a registry keeps.
const COMPILED_CACHE_BYTES: usize = 16 * 1024 * 1024;
const FILES_CACHE_BYTES: usize = 64 * 1024 * 1024;
const LOCKED_TIME_LIMIT: Duration = Duration::from_secs(5);
const LOCKED_MEMORY_LIMIT: usize = 32 * 1024 * 1024;

/// How `${expr}` output is encoded. `Html` also serves XML: both escape `& < > " '`, and `{` as `&#123;`, as
/// `WebUtilities.encodeHtml` does, so a stored value's `{{ }}` in a qvt page is not an expression of its Vue template.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Escape {
    None,
    Html,
}

/// Which names the template sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Live,
    Snapshot,
}

/// A renderer for one template syntax. Conf maps a file extension to an implementation.
pub trait TemplateRenderer: Send + Sync {
    /// Render `source`. Trusted renderers read the live context and add the entries of `data` in a
    /// frame of their own. A locked-down renderer sees only `data`.
    ///
    /// # Errors
    ///
    /// Returns an error when the template does not compile or throws.
    fn render(&self, source: &str, data: Option<&Value>) -> Result<String, Error>;

    /// The compiled form, for a renderer that has one. Used to check a template without running it.
    ///
    /// # Errors
    ///
    /// Returns an error when the template does not compile.
    fn check(&self, source: &str) -> Result<(), Error>;

    /// The text a file template is kept as between renders. Markdown is converted once here, as
    /// Java keeps the rendered markdown of a location in `resource.markdown.location`.
    ///
    /// # Errors
    ///
    /// Returns an error when the source cannot be prepared.
    fn prepare(&self, source: &str) -> Result<String, Error> {
        Ok(source.to_string())
    }

    /// Render text that `prepare` returned.
    ///
    /// # Errors
    ///
    /// Returns an error when the template does not compile or throws.
    fn render_prepared(&self, prepared: &str, data: Option<&Value>) -> Result<String, Error> {
        self.render(prepared, data)
    }

    /// Whether the output depends on the `sri.baseLinkUrl` of the screen being rendered, as markdown's relative
    /// links do. Such a file is rendered from its source with [`Self::render`] while a base is set, not from the
    /// kept prepared text, which was made without one.
    fn links_follow_base(&self) -> bool {
        false
    }
}

/// The trusted fancy renderer: the live context, `ec` and `sri`.
pub struct FancyRenderer {
    escape: Escape,
}

/// The locked-down fancy renderer: only the snapshot of the map passed in.
pub struct LockedRenderer {
    escape: Escape,
}

impl TemplateRenderer for FancyRenderer {
    fn render(&self, source: &str, data: Option<&Value>) -> Result<String, Error> {
        let compiled = compiled(source, self.escape, Scope::Live)?;
        let _frame = data.is_some().then(super::ContextFrame::push);
        if let Some(Value::Map(entries)) = data {
            super::put_context_all(entries);
        }
        super::oxide::templates::run_live(&compiled)
    }

    fn check(&self, source: &str) -> Result<(), Error> {
        compiled(source, self.escape, Scope::Live).map(|_| ())
    }
}

impl TemplateRenderer for LockedRenderer {
    fn render(&self, source: &str, data: Option<&Value>) -> Result<String, Error> {
        let compiled = compiled(source, self.escape, Scope::Snapshot)?;
        let json = data.map_or_else(|| "{}".to_string(), snapshot_json);
        render_locked(&compiled, &json)
    }

    fn check(&self, source: &str) -> Result<(), Error> {
        compiled(source, self.escape, Scope::Snapshot).map(|_| ())
    }
}

/// `.md` and `.markdown`: CommonMark with tables to HTML, raw HTML passed through as Java's
/// flexmark renderer does. There is no context: the file is not a template.
pub struct MarkdownRenderer;

impl TemplateRenderer for MarkdownRenderer {
    fn render(&self, source: &str, _data: Option<&Value>) -> Result<String, Error> {
        Ok(moqui_lib::markdown::to_html_with_base(
            source,
            current_base_link_url().as_deref(),
        ))
    }

    fn check(&self, _source: &str) -> Result<(), Error> {
        Ok(())
    }

    fn prepare(&self, source: &str) -> Result<String, Error> {
        Ok(moqui_lib::markdown::to_html(source))
    }

    fn render_prepared(&self, prepared: &str, _data: Option<&Value>) -> Result<String, Error> {
        Ok(prepared.to_string())
    }

    fn links_follow_base(&self) -> bool {
        true
    }
}

/// `.md.fancy` and `.markdown.fancy`, the port of Java's `.md.ftl`: the markdown is converted to
/// HTML first and the result is a trusted fancy template. Unlike Java, the tags and `${}` of the
/// template are set aside before the markdown pass, so markdown does not escape their text, and
/// `${}` output is HTML escaped as in `.html.fancy` (FreeMarker in Java did not escape it).
pub struct MarkdownFancyRenderer;

impl TemplateRenderer for MarkdownFancyRenderer {
    fn render(&self, source: &str, data: Option<&Value>) -> Result<String, Error> {
        let prepared = markdown_fancy_source_with_base(source, current_base_link_url().as_deref())?;
        self.render_prepared(&prepared, data)
    }

    fn check(&self, source: &str) -> Result<(), Error> {
        FancyRenderer { escape: Escape::Html }.check(&self.prepare(source)?)
    }

    fn prepare(&self, source: &str) -> Result<String, Error> {
        markdown_fancy_source(source)
    }

    fn render_prepared(&self, prepared: &str, data: Option<&Value>) -> Result<String, Error> {
        FancyRenderer { escape: Escape::Html }.render(prepared, data)
    }

    fn links_follow_base(&self) -> bool {
        true
    }
}

/// The `sri.baseLinkUrl` of the screen being rendered, when one is set and not empty.
fn current_base_link_url() -> Option<String> {
    crate::screen::with_current_render(|state| state.base_link_url.borrow().clone())
        .flatten()
        .filter(|base| !base.is_empty())
}

/// The fancy template that a markdown template becomes: the markdown converted to HTML with each
/// tag, comment, `${}` and escape of the template put back as written. A tag alone in a paragraph
/// loses the paragraph, so a tag on its own line stays on its own line. A tag alone on a line inside
/// a table loses the row the markdown made of it, so a `<#list>` around a row repeats the row; Java's
/// `.md.ftl` also ran markdown first, and there the tag stayed in a row of its own.
///
/// # Errors
///
/// Returns an error when a tag or `${` of the template is not closed.
pub fn markdown_fancy_source(source: &str) -> Result<String, Error> {
    markdown_fancy_source_with_base(source, None)
}

/// [`markdown_fancy_source`] with the relative links of the markdown resolved against `base`, as
/// [`moqui_lib::markdown::to_html_with_base`]. A destination that starts with a `${}` of the template is left as
/// written: what it evaluates to is not known here.
///
/// # Errors
///
/// Same as [`markdown_fancy_source`].
pub fn markdown_fancy_source_with_base(source: &str, base: Option<&str>) -> Result<String, Error> {
    let mut prefix_number = 0;
    let prefix = loop {
        let candidate = format!("mqfancy{prefix_number}p");
        if !source.contains(&candidate) {
            break candidate;
        }
        prefix_number += 1;
    };
    let mut held: Vec<Held> = Vec::new();
    let mut markdown = String::with_capacity(source.len());
    let mut index = 0;
    while index < source.len() {
        let rest = &source[index..];
        let span = if rest.starts_with("\\${") || rest.starts_with("\\<#") {
            Some((index + 3, false))
        } else if rest.starts_with("<#--") {
            let end = rest
                .find("-->")
                .ok_or_else(|| fail(source, index, "comment is not closed"))?;
            Some((index + end + 3, true))
        } else if rest.starts_with("${") {
            let end = interp_end(source, index)?;
            Some((end + 1, false))
        } else if rest.starts_with("<#") || rest.starts_with("</#") || rest.starts_with("<@") || rest.starts_with("</@")
        {
            let (_, next) = tag(source, index)?;
            Some((next, true))
        } else {
            None
        };
        if let Some((end, is_tag)) = span {
            let placeholder = format!("{prefix}{}x", held.len());
            markdown.push_str(&placeholder);
            held.push(Held {
                placeholder,
                original: source[index..end].to_string(),
                is_tag,
            });
            index = end;
        } else {
            let ch = rest.chars().next().unwrap_or('\u{FFFD}');
            markdown.push(ch);
            index += ch.len_utf8();
        }
    }
    let markdown_html = match base.filter(|base| !base.is_empty()) {
        Some(base) => moqui_lib::markdown::to_html_mapped(&markdown, |dest| {
            (!dest.starts_with(&prefix))
                .then(|| moqui_lib::markdown::resolve_link(base, dest))
                .flatten()
        }),
        None => moqui_lib::markdown::to_html(&markdown),
    };
    let mut html = lift_tag_rows(&markdown_html, &prefix, &held);
    for Held {
        placeholder,
        original,
        is_tag,
    } in &held
    {
        if *is_tag {
            html = html.replace(&format!("<p>{placeholder}</p>"), original);
        }
        html = html.replace(placeholder, original);
    }
    Ok(html)
}

/// A piece of the fancy source that markdown must not see, and the placeholder that stands for it.
struct Held {
    placeholder: String,
    original: String,
    /// A tag (or comment) rather than an expression: its line may become a table row or a paragraph to lift.
    is_tag: bool,
}

/// The markdown HTML with each table row that markdown made of a tag line replaced by the line's
/// placeholders: a row whose first cell is only tag placeholders and whose other cells are empty.
/// pulldown-cmark writes each body row on a line of its own.
fn lift_tag_rows(html: &str, prefix: &str, held: &[Held]) -> String {
    let mut out = String::with_capacity(html.len());
    for line in html.split_inclusive('\n') {
        match tag_row_text(line.trim_end_matches('\n'), prefix, held) {
            Some(tags) => {
                out.push_str(tags);
                out.push('\n');
            }
            None => out.push_str(line),
        }
    }
    out
}

/// The first cell's text when `row` is a table row of tag placeholders alone, else `None`.
fn tag_row_text<'a>(row: &'a str, prefix: &str, held: &[Held]) -> Option<&'a str> {
    let mut cells = row.strip_prefix("<tr>")?.strip_suffix("</tr>")?;
    let mut first = None;
    while !cells.is_empty() {
        let (_, cell) = cells.strip_prefix("<td")?.split_once('>')?;
        let (content, after) = cell.split_once("</td>")?;
        if first.is_none() {
            first = Some(content);
        } else if !content.is_empty() {
            return None;
        }
        cells = after;
    }
    let text = first?;
    let mut rest = text.trim();
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let after = rest.strip_prefix(prefix)?;
        let (digits, after) = after.split_at_checked(after.find(|c: char| !c.is_ascii_digit())?)?;
        let index: usize = digits.parse().ok()?;
        if !held.get(index)?.is_tag {
            return None;
        }
        rest = after.strip_prefix('x')?.trim_start();
    }
    Some(text)
}

/// The renderer a conf `class` names: `fancy`, `fancy-html`, `fancy-locked`, `fancy-locked-html`,
/// `markdown` or `markdown-fancy`.
pub fn renderer_by_class(class: &str) -> Option<Arc<dyn TemplateRenderer>> {
    Some(match class {
        "markdown" => Arc::new(MarkdownRenderer),
        "markdown-fancy" => Arc::new(MarkdownFancyRenderer),
        "fancy" => Arc::new(FancyRenderer { escape: Escape::None }),
        "fancy-html" => Arc::new(FancyRenderer { escape: Escape::Html }),
        "fancy-locked" => Arc::new(LockedRenderer { escape: Escape::None }),
        "fancy-locked-html" => Arc::new(LockedRenderer { escape: Escape::Html }),
        _ => return None,
    })
}

/// Render `source` as a trusted fancy template with the live context.
///
/// # Errors
///
/// Returns an error when the template does not compile or throws.
pub fn render_trusted(source: &str, escape: Escape) -> Result<String, Error> {
    FancyRenderer { escape }.render(source, None)
}

/// Render `source` in the locked-down renderer with the snapshot of `data`.
///
/// # Errors
///
/// Returns an error when the template does not compile or throws.
pub fn render_locked_with(source: &str, escape: Escape, data: &Value) -> Result<String, Error> {
    LockedRenderer { escape }.render(source, Some(data))
}

/// Check that a fancy template compiles, including a parse of every expression.
///
/// # Errors
///
/// Returns the first compile error with its line.
pub fn check_template(source: &str) -> Result<(), Error> {
    compile(source, Escape::None, Scope::Live).map(|_| ())
}

/// The renderers registered in conf, by extension, and the compiled form of file templates.
pub struct TemplateRegistry {
    by_extension: Vec<(String, Arc<dyn TemplateRenderer>)>,
    /// The prepared text of a file template by location, with the stamp it was prepared at.
    files: Mutex<super::bounded::BoundedMap<String, (i64, Arc<str>)>>,
}

impl TemplateRegistry {
    pub fn of(factory: &ExecutionContextFactory) -> Arc<Self> {
        factory.conf_derived(|factory| Self::parse_with_native(&factory.conf_text(), Some(factory.native())))
    }

    #[cfg(test)]
    fn parse(conf_text: &str) -> Self {
        Self::parse_with_native(conf_text, None)
    }

    fn parse_with_native(conf_text: &str, native: Option<&crate::native::NativeRegistry>) -> Self {
        let mut by_extension = Vec::new();
        if let Ok(root) = moqui_lib::node::MNode::parse_shared("moqui-conf", conf_text) {
            for facade in root.named_iter("resource-facade") {
                for entry in facade.named_iter("template-renderer") {
                    let (Some(extension), Some(class)) = (entry.attribute("extension"), entry.attribute("class"))
                    else {
                        continue;
                    };
                    if let Some(renderer) =
                        renderer_by_class(&class).or_else(|| native.and_then(|registry| registry.template_for(&class)))
                    {
                        by_extension.push((extension, renderer));
                    }
                }
            }
        }
        // A factory with no conf still renders `.fancy` and markdown files.
        if by_extension.is_empty() {
            for (extension, class) in [
                ("fancy", "fancy"),
                ("html.fancy", "fancy-html"),
                ("fancy-locked", "fancy-locked"),
                ("html.fancy-locked", "fancy-locked-html"),
                ("md", "markdown"),
                ("markdown", "markdown"),
                ("md.fancy", "markdown-fancy"),
                ("markdown.fancy", "markdown-fancy"),
            ] {
                if let Some(renderer) = renderer_by_class(class) {
                    by_extension.push((extension.to_string(), renderer));
                }
            }
        }
        Self {
            by_extension,
            files: Mutex::new(super::bounded::BoundedMap::with_bytes(MAX_COMPILED, FILES_CACHE_BYTES)),
        }
    }

    /// The registered extensions, in conf order without repeats (`ResourceFacade.getTemplateRendererExtensionSet`).
    pub fn extensions(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.by_extension
            .iter()
            .filter(|(extension, _)| seen.insert(extension.clone()))
            .map(|(extension, _)| extension.clone())
            .collect()
    }

    /// The renderer for the longest registered extension `location` ends with.
    pub fn renderer_for(&self, location: &str) -> Option<Arc<dyn TemplateRenderer>> {
        // A `#version` suffix names a version, not part of the file name.
        let location = location.split('#').next().unwrap_or(location);
        let name = location.rsplit('/').next().unwrap_or(location);
        self.by_extension
            .iter()
            .filter(|(extension, _)| name.len() > extension.len() && name.ends_with(&format!(".{extension}")))
            .max_by_key(|(extension, _)| extension.len())
            .map(|(_, renderer)| Arc::clone(renderer))
    }

    /// The renderer for `location`, else for `default_extension` used as an extension (Java's `template(location,
    /// defaultExtension)`, which a screen `<text template>` passes), else none.
    pub fn renderer_with_default(&self, location: &str, default_extension: &str) -> Option<Arc<dyn TemplateRenderer>> {
        self.renderer_for(location).or_else(|| {
            let extension = default_extension.trim().trim_start_matches('.');
            (!extension.is_empty() && extension != "true")
                .then(|| self.renderer_for(&format!("template.{extension}")))?
        })
    }

    /// Render a file template. `ec.resource.template`. The prepared text (the HTML of a markdown
    /// file) is kept by location and last-modified time, and the compiled form by its text. A
    /// location whose extension has no renderer is its text, as in Java.
    ///
    /// # Errors
    ///
    /// Returns an error when the file is missing or the template fails.
    pub fn render_location(
        &self,
        factory: &ExecutionContextFactory,
        location: &str,
        data: Option<&Value>,
    ) -> Result<String, Error> {
        self.render_location_default(factory, location, data, "")
    }

    /// [`Self::render_location`] with Java's default extension for a location that has no renderer of its own.
    ///
    /// # Errors
    ///
    /// Same as [`Self::render_location`].
    pub fn render_location_default(
        &self,
        factory: &ExecutionContextFactory,
        location: &str,
        data: Option<&Value>,
        default_extension: &str,
    ) -> Result<String, Error> {
        let Some(renderer) = self.renderer_with_default(location, default_extension) else {
            return self.location_text(factory, location).map(|text| text.to_string());
        };
        if renderer.links_follow_base() && current_base_link_url().is_some() {
            return renderer.render(&self.location_text(factory, location)?, data);
        }
        let text = self.prepared(factory, location, &format!("t:{location}"), |source| {
            renderer.prepare(source)
        })?;
        renderer.render_prepared(&text, data)
    }

    /// Drop every kept file text: a dev reload of a changed template or text file, whose modified time a coarse file
    /// system may leave the same for two quick saves (plans/archive/design-dev-aide.md 6.1, F6).
    pub fn forget_texts(&self) {
        lock(&self.files).clear();
    }

    /// The text of a file, kept by location and last-modified time as Java's `resource.text.location`.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be read.
    pub fn location_text(&self, factory: &ExecutionContextFactory, location: &str) -> Result<Arc<str>, Error> {
        self.prepared(factory, location, &format!("x:{location}"), |source| {
            Ok(source.to_string())
        })
    }

    fn prepared(
        &self,
        factory: &ExecutionContextFactory,
        location: &str,
        key: &str,
        prepare: impl FnOnce(&str) -> Result<String, Error>,
    ) -> Result<Arc<str>, Error> {
        let resources = factory.resource();
        let path = location.split('#').next().unwrap_or(location);
        // A `#versionName` suffix on storage that keeps versions renders that version, as Java's `getLocationText`.
        let versioned = resources.supports_version(path);
        let version = crate::context::split_version(location)
            .map(|(_, version)| version)
            .filter(|_| versioned);
        let resource = resources.get(path)?;
        // A file is kept by its modified time. A database or http resource, or a version, has none, and its text is
        // already in hand, so it is kept by a hash of that text: the markdown is not converted again. Storage that
        // keeps versions is kept by its text too: a git commit's time is whole seconds, the same for two quick saves.
        let modified = if versioned { None } else { resource.last_modified() };
        let (stamp, source) = match (version, modified) {
            (Some(version), _) => {
                let source = resources
                    .version_text(path, version)?
                    .ok_or_else(|| Error::new(format!("version {version} not found: {path}")))?;
                (text_stamp(&source), Some(source))
            }
            (None, Some(modified)) => (modified, None),
            (None, None) => {
                let source = resource.read_text()?;
                (text_stamp(&source), Some(source))
            }
        };
        let cached = lock(&self.files)
            .get(key)
            .filter(|(kept, _)| *kept == stamp)
            .map(|(_, text)| text);
        if let Some(text) = cached {
            return Ok(text);
        }
        let source = match source {
            Some(source) => source,
            None => resource.read_text()?,
        };
        let text: Arc<str> = prepare(&source)?.into();
        lock(&self.files).insert_sized(key.to_string(), (stamp, Arc::clone(&text)), text.len());
        Ok(text)
    }
}

/// A stamp for text with no modified time: FNV-1a of the bytes.
fn text_stamp(text: &str) -> i64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    i64::from_ne_bytes(hash.to_ne_bytes())
}

// ---- cache of compiled functions, by source text ----

/// One map for each escape and scope, so a render looks its source up by `&str`, with no key made per render. Each
/// map holds at most `MAX_COMPILED` entries of at most `COMPILED_CACHE_BYTES`.
type CompiledCache = Mutex<[super::bounded::BoundedMap<String, Arc<str>>; 4]>;

fn cache() -> &'static CompiledCache {
    static CACHE: std::sync::OnceLock<CompiledCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        Mutex::new(std::array::from_fn(|_| {
            super::bounded::BoundedMap::with_bytes(MAX_COMPILED, COMPILED_CACHE_BYTES)
        }))
    })
}

fn compiled(source: &str, escape: Escape, scope: Scope) -> Result<Arc<str>, Error> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(Error::new(format!(
            "the template has {} bytes and may have {MAX_SOURCE_BYTES}",
            source.len()
        )));
    }
    let slot = usize::from(escape == Escape::Html) * 2 + usize::from(scope == Scope::Snapshot);
    if let Some(found) = lock(cache())[slot].get(source) {
        return Ok(found);
    }
    let made: Arc<str> = Arc::from(compile(source, escape, scope)?);
    lock(cache())[slot].insert_sized(source.to_string(), Arc::clone(&made), source.len() + made.len());
    Ok(made)
}

// ---- compiler ----

/// A piece of a template. The theme adapter reads the tags and expressions of a source with their offsets
/// ([`tokens_at`]) to check them with a file and line (`script/theme`).
#[derive(Debug, PartialEq)]
pub(crate) enum Token {
    Text(String),
    Interp(String),
    If(String),
    ElseIf(String),
    Else,
    EndIf,
    List(String, String),
    EndList,
    Assign(String, String),
    Comment,
}

impl Token {
    fn is_tag(&self) -> bool {
        !matches!(self, Token::Text(_) | Token::Interp(_))
    }
}

/// The globals the prelude calls, taken before the template function is made, so a template that assigns one of their
/// names (`<#assign String = ...>`, a `var` of the function) does not change its escaping or its lists.
const INTRINSICS: &str = "const $String = String, $Array = Array, $Object = Object, $Symbol = Symbol;\n";

const PRELUDE: &str = r#"const $escAny = /[&<>"'{]/, $escAll = /[&<>"'{]/g;
const $esc = (v) => { const s = $String(v); return $escAny.test(s) ? s.replace($escAll, (c) => c === "&" ? "&amp;" : c === "<" ? "&lt;" : c === ">" ? "&gt;" : c === '"' ? "&quot;" : c === "{" ? "&#123;" : "&#39;") : s; };
class $Raw { constructor(s) { this.s = s; } }
const $s = (v) => v instanceof $Raw ? v.s : v == null ? "" : $String(v);
const $h = (v) => v instanceof $Raw ? v.s : v == null ? "" : $esc(v);
const html = (v) => new $Raw($h(v));
const raw = (v) => new $Raw($s(v));
const cssString = (v) => new $Raw('"' + $s(v).replace(/[\\"<>\r\n]/g, (c) => c === "\n" ? "\\A " : "\\" + c.charCodeAt(0).toString(16).toUpperCase() + " ") + '"');
const $list = (v) => v == null ? [] : $Array.isArray(v) ? v : typeof v === "string" ? [v] : typeof v[$Symbol.iterator] === "function" ? $Array.from(v) : typeof v.length === "number" ? $Array.from({length: v.length}, (_, i) => v[i]) : $Object.values(v);
"#;

/// A live template's output: written through `sri.write` as it goes when the screen render asked for it ([`writing`]),
/// so it streams and keeps its place around a screen it renders (`${sri.renderSubscreen()}`), else gathered and
/// returned.
const LIVE_OUT: &str = "const $o = typeof sri !== \"undefined\" && typeof sri.takeTemplateWrite === \"function\" && \
sri.takeTemplateWrite() ? { push: (s) => { if (s !== \"\") sri.write(s); }, join: () => \"\" } : [];\n";

/// A snapshot template's output, always returned: it has no `sri`.
const SNAPSHOT_OUT: &str = "const $o = [];\n";

/// The statements for a template, without the prelude and the function around them.
fn compile_body(source: &str, escape: Escape) -> Result<String, Error> {
    let tokens = tokenize(source)?;
    generate(&tokens, escape, source)
}

/// [`compile_on_stack`] on a thread with the parse stack: oxc's parser recurses for each level of an expression's
/// nesting, with no stack check, and a template is untrusted text (SEC-SCR-82).
fn compile(source: &str, escape: Escape, scope: Scope) -> Result<String, Error> {
    super::parse::on_parse_stack(|| compile_on_stack(source, escape, scope))?
}

fn compile_on_stack(source: &str, escape: Escape, scope: Scope) -> Result<String, Error> {
    let body = compile_body(source, escape)?;
    // An `<#assign>` is a `var` of the function, and a `var` is hoisted: without this, the name reads `undefined`
    // before the assign instead of the context's value. The live form starts each assigned name from the context.
    let mut declared = String::new();
    let mut assigned = HashSet::new();
    for token in tokenize(source)? {
        if let Token::Assign(name, _) = token {
            if !assigned.contains(&name) {
                declared.push_str(&format!("var {name} = globalThis.{name};\n"));
                assigned.insert(name);
            }
        }
    }
    let text = match scope {
        Scope::Live => format!(
            "(function(){{\n{INTRINSICS}return function(){{\n{PRELUDE}{LIVE_OUT}{declared}{body}return $o.join(\"\");\n}};\n}})()"
        ),
        // The live form's shape over the snapshot: each name the body reads or writes is a variable of the function's
        // own frame, read once from the snapshot by `$scope`'s reader (plans/archive/Script-Engine-Oxide.md section 5.4). A
        // name the body does not name is not reached: code a template makes at run time (`Function`, indirect `eval`)
        // sees only the frozen globals.
        //
        // The function is kept and called for every render on the thread, so nothing of it may carry a value from one
        // render to the next: it is strict (no `arguments.callee`, `this` is undefined, an assignment to a frozen
        // global's property throws), and it and its prototype are frozen.
        Scope::Snapshot => {
            let mut names = String::new();
            for name in snapshot_names(&body) {
                names.push_str(&format!("var {name} = $n({});\n", js_string(&name)));
            }
            format!(
                "(function(){{\n\"use strict\";\n{INTRINSICS}const $t = function($data){{\nconst $n = $scope($data);\n\
                 {PRELUDE}{SNAPSHOT_OUT}{names}{body}return $o.join(\"\");\n}};\n$Object.freeze($t.prototype);\nreturn $Object.freeze($t);\n}})()"
            )
        }
    };
    super::check_program(&text).map_err(|err| Error::new(format!("template does not compile: {}", err.message())))?;
    Ok(text)
}

/// The names a snapshot template's body uses as variables, each once in the order first seen: every identifier of
/// the parsed body but a member's or property's name and a label. A name the body binds itself (a list variable, an
/// arrow's parameter) may be among them; it is shadowed where it is bound. Names that start with `$`, the prelude's
/// `html`, `raw` and `cssString`, `arguments` and `eval`, and the words strict code reserves are left to the function
/// and the global object.
fn snapshot_names(body: &str) -> Vec<String> {
    use serde_json::Value as Json;
    fn walk<'a>(node: &'a Json, seen: &mut HashSet<&'a str>, names: &mut Vec<String>) {
        match node {
            Json::Array(items) => items.iter().for_each(|item| walk(item, seen, names)),
            Json::Object(fields) => {
                let kind = fields.get("type").and_then(Json::as_str).unwrap_or("");
                if kind == "Identifier" {
                    if let Some(name) = fields.get("name").and_then(Json::as_str) {
                        let kept = !name.starts_with('$')
                            && !matches!(
                                name,
                                "html"
                                    | "raw"
                                    | "cssString"
                                    | "arguments"
                                    | "eval"
                                    | "implements"
                                    | "interface"
                                    | "let"
                                    | "package"
                                    | "private"
                                    | "protected"
                                    | "public"
                                    | "static"
                                    | "yield"
                                    | "await"
                            )
                            && seen.insert(name);
                        if kept {
                            names.push(name.to_string());
                        }
                    }
                    return;
                }
                let computed = fields.get("computed").and_then(Json::as_bool) == Some(true);
                for (field, child) in fields {
                    let skipped = match field.as_str() {
                        "property" => kind == "MetaProperty" || (kind == "MemberExpression" && !computed),
                        "key" => !computed,
                        "label" | "meta" => true,
                        _ => false,
                    };
                    if !skipped {
                        walk(child, seen, names);
                    }
                }
            }
            _ => {}
        }
    }
    super::parse::with_arena(|allocator| {
        let parsed = oxc_parser::Parser::new(allocator, body, oxc_span::SourceType::default()).parse();
        let mut names = Vec::new();
        if let Ok(tree) = serde_json::from_str::<Json>(&parsed.program.to_estree_json(false, false)) {
            walk(&tree, &mut HashSet::new(), &mut names);
        }
        names
    })
}

pub(crate) fn line_of(source: &str, offset: usize) -> usize {
    source[..offset.min(source.len())].matches('\n').count() + 1
}

fn fail(source: &str, offset: usize, message: &str) -> Error {
    Error::new(format!("template line {}: {message}", line_of(source, offset)))
}

/// Where the `${` expression that starts at `from` (just after the `${`) ends: the index of its closing `}`, read as
/// the template reads it (strings, template literals, comments and regular expressions skipped), or `None` when it is
/// not closed. For a lint or a tool that looks at the expressions of a template's text.
pub fn interpolation_end(source: &str, from: usize) -> Option<usize> {
    scan_expression(source, from, b'}')
}

/// Where the expression that starts at `from` ends: the first `>` (or `}`) outside brackets, strings, template
/// literals, comments and regular expression literals. An arrow `=>` does not end a tag. The expression is
/// JavaScript, so a `//` comment runs to the end of its line and a `/* */` comment to its `*/`. A `/` starts a
/// regular expression where an operand may come (at the start, after a punctuator other than `)` and `]`, or after a
/// keyword such as `return`; a word after `.` or `?.` is a property name, not a keyword), and divides everywhere else,
/// as after a postfix `++` or `--`.
pub(crate) fn scan_expression(source: &str, from: usize, terminator: u8) -> Option<usize> {
    scan(source, from, terminator).ok()
}

/// Why [`scan`] found no end.
#[derive(Debug, PartialEq, Eq)]
enum Unclosed {
    /// The source ended first.
    End,
    /// A `//` comment in a tag, which would run past the tag's `>`.
    LineCommentInTag,
    /// Brackets and `${` inside template literals nested deeper than [`MAX_NESTING`].
    TooDeep,
}

/// The deepest an expression the tokenizer scans may nest, its brackets and its `${` inside template literals together
/// (SEC-SCR-82). [`scan`] calls itself for each `${` in a template literal, so a source of `` `${ `` repeated would
/// overflow the native stack and end the process; and oxc's parser, which each expression and the generated program
/// go through, recurses for each bracket (10,000 overflow a service worker's stack). Real templates nest a few.
const MAX_NESTING: usize = 64;

/// The end of the `${` at `index`: the offset of its `}`.
fn interp_end(source: &str, index: usize) -> Result<usize, Error> {
    scan(source, index + 2, b'}').map_err(|why| match why {
        Unclosed::TooDeep => fail(
            source,
            index,
            &format!("${{ nests brackets or template literals deeper than {MAX_NESTING}"),
        ),
        Unclosed::End | Unclosed::LineCommentInTag => fail(source, index, "${ has no closing }"),
    })
}

/// [`scan_expression`], saying why it found no end.
fn scan(source: &str, from: usize, terminator: u8) -> Result<usize, Unclosed> {
    scan_nested(source, from, terminator, 0)
}

/// [`scan`] inside `nesting` levels of brackets and `${` in template literals.
fn scan_nested(source: &str, from: usize, terminator: u8, nesting: usize) -> Result<usize, Unclosed> {
    if nesting > MAX_NESTING {
        return Err(Unclosed::TooDeep);
    }
    let bytes = source.as_bytes();
    let mut depth = 0usize;
    let mut index = from;
    let mut operand_next = true;
    let mut property_next = false;
    while index < bytes.len() {
        let byte = bytes[index];
        let property = property_next;
        if !byte.is_ascii_whitespace() {
            property_next = byte == b'.';
        }
        match byte {
            b'\'' | b'"' => {
                index += 1;
                while index < bytes.len() && bytes[index] != byte {
                    if bytes[index] == b'\\' {
                        index += 1;
                    }
                    index += 1;
                }
                operand_next = false;
            }
            b'`' => {
                index += 1;
                while index < bytes.len() && bytes[index] != b'`' {
                    if bytes[index] == b'\\' {
                        index += 1;
                    } else if bytes[index] == b'$' && bytes.get(index + 1) == Some(&b'{') {
                        index = scan_nested(source, index + 2, b'}', nesting + depth + 1)?;
                    }
                    index += 1;
                }
                operand_next = false;
            }
            b'/' if bytes.get(index + 1) == Some(&b'/') && terminator == b'>' => {
                return Err(Unclosed::LineCommentInTag);
            }
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                index = source[index..].find('\n').map_or(bytes.len(), |at| index + at);
                continue;
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index += 2 + source[index + 2..].find("*/").ok_or(Unclosed::End)? + 2;
                continue;
            }
            b'/' if operand_next => {
                if let Some(end) = regex_end(bytes, index) {
                    index = end;
                    operand_next = false;
                    continue;
                }
            }
            _ if is_word_byte(byte) => {
                let start = index;
                while index < bytes.len() && is_word_byte(bytes[index]) {
                    index += 1;
                }
                operand_next = !property && OPERAND_KEYWORDS.contains(&&source[start..index]);
                continue;
            }
            _ if byte.is_ascii_whitespace() => {}
            // a postfix `++` or `--` leaves an operand, a prefix one an operator: what may come next is as it was
            b'+' | b'-' if bytes.get(index + 1) == Some(&byte) => {
                index += 2;
                continue;
            }
            b'(' | b'[' | b'{' => {
                depth += 1;
                if nesting + depth > MAX_NESTING {
                    return Err(Unclosed::TooDeep);
                }
                operand_next = true;
            }
            b')' | b']' => {
                depth = depth.saturating_sub(1);
                operand_next = false;
            }
            b'}' if terminator == b'}' && depth == 0 => return Ok(index),
            b'}' => {
                depth = depth.saturating_sub(1);
                operand_next = true;
            }
            b'>' if terminator == b'>' && depth == 0 && (index == 0 || bytes[index - 1] != b'=') => {
                return Ok(index);
            }
            _ => operand_next = true,
        }
        index += 1;
    }
    Err(Unclosed::End)
}

/// The keywords after which an operand, and so a regular expression, may come.
const OPERAND_KEYWORDS: [&str; 14] = [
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
    "await",
];

/// A byte of an identifier, a keyword or a number (any byte of a non-ASCII character counts).
fn is_word_byte(byte: u8) -> bool {
    byte == b'_' || byte == b'$' || byte.is_ascii_alphanumeric() || byte >= 0x80
}

/// Where the regular expression literal that starts with the `/` at `start` ends: after its closing `/` and its
/// flags. `None` when its line ends first, as no regular expression does; the `/` then divides.
fn regex_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut index = start + 1;
    let mut in_class = false;
    loop {
        match *bytes.get(index)? {
            b'\n' | b'\r' => return None,
            b'\\' => index += 1,
            b'[' => in_class = true,
            b']' => in_class = false,
            b'/' if !in_class => break,
            _ => {}
        }
        index += 1;
    }
    index += 1;
    while bytes.get(index).is_some_and(u8::is_ascii_alphabetic) {
        index += 1;
    }
    Some(index)
}

fn tokenize(source: &str) -> Result<Vec<Token>, Error> {
    let tokens = tokens_at(source)?.into_iter().map(|(_, token)| token).collect();
    Ok(strip_tag_lines(tokens))
}

/// The tokens of `source` with the byte offset each starts at, before tag-only lines are stripped.
///
/// # Errors
///
/// Returns the first error of a tag or `${` that is not closed or not part of the dialect, with its line.
pub(crate) fn tokens_at(source: &str) -> Result<Vec<(usize, Token)>, Error> {
    let mut tokens = Vec::new();
    let mut text = String::new();
    let mut text_start = 0;
    let mut index = 0;
    macro_rules! flush {
        () => {
            if !text.is_empty() {
                tokens.push((text_start, Token::Text(std::mem::take(&mut text))));
            }
        };
    }
    while index < source.len() {
        let rest = &source[index..];
        if text.is_empty() {
            text_start = index;
        }
        if rest.starts_with("\\${") {
            text.push_str("${");
            index += 3;
        } else if rest.starts_with("\\<#") {
            text.push_str("<#");
            index += 3;
        } else if rest.starts_with("<#--") {
            let end = rest
                .find("-->")
                .ok_or_else(|| fail(source, index, "comment is not closed"))?;
            flush!();
            tokens.push((index, Token::Comment));
            index += end + 3;
        } else if rest.starts_with("${") {
            let end = interp_end(source, index)?;
            flush!();
            tokens.push((index, Token::Interp(source[index + 2..end].to_string())));
            index = end + 1;
        } else if rest.starts_with("<#") || rest.starts_with("</#") || rest.starts_with("<@") || rest.starts_with("</@")
        {
            flush!();
            let (token, next) = tag(source, index)?;
            tokens.push((index, token));
            index = next;
        } else {
            let ch = rest.chars().next().unwrap_or('\u{FFFD}');
            text.push(ch);
            index += ch.len_utf8();
        }
    }
    flush!();
    Ok(tokens)
}

fn tag(source: &str, start: usize) -> Result<(Token, usize), Error> {
    let rest = &source[start..];
    if rest.starts_with("<@") || rest.starts_with("</@") {
        return Err(fail(
            source,
            start,
            "FreeMarker macro calls are not part of the fancy dialect",
        ));
    }
    let closing = rest.starts_with("</#");
    let name_start = start + if closing { 3 } else { 2 };
    let name_end = source[name_start..]
        .find(|ch: char| !ch.is_ascii_alphabetic())
        .map_or(source.len(), |at| name_start + at);
    let name = &source[name_start..name_end];
    let simple = |source: &str, from: usize| -> Result<usize, Error> {
        let trimmed = source[from..].trim_start();
        if trimmed.starts_with('>') {
            Ok(source.len() - trimmed.len() + 1)
        } else {
            Err(fail(source, start, &format!("<#{name}> takes no arguments")))
        }
    };
    if closing {
        let next = simple(source, name_end)?;
        return match name {
            "if" => Ok((Token::EndIf, next)),
            "list" => Ok((Token::EndList, next)),
            _ => Err(fail(source, start, &format!("unknown tag </#{name}>"))),
        };
    }
    if name == "else" {
        return Ok((Token::Else, simple(source, name_end)?));
    }
    if !matches!(name, "if" | "elseif" | "list" | "assign") {
        return Err(fail(
            source,
            start,
            &format!("unknown tag <#{name}>; the dialect has if, elseif, else, list and assign"),
        ));
    }
    let end = scan(source, name_end, b'>').map_err(|why| match why {
        Unclosed::LineCommentInTag => fail(source, start, &format!("a // comment in a tag (<#{name}>): use /* */")),
        Unclosed::End => fail(source, start, &format!("<#{name} has no closing >")),
        Unclosed::TooDeep => fail(
            source,
            start,
            &format!("<#{name}> nests brackets or template literals deeper than {MAX_NESTING}"),
        ),
    })?;
    let argument = source[name_end..end].trim().to_string();
    if argument.is_empty() {
        return Err(fail(source, start, &format!("<#{name}> needs an expression")));
    }
    let token = match name {
        "if" => Token::If(argument),
        "elseif" => Token::ElseIf(argument),
        "list" => {
            let (items, variable) = split_last_word(&argument, "as")
                .ok_or_else(|| fail(source, start, "<#list> needs `expression as name`"))?;
            if !is_identifier(variable) {
                return Err(fail(source, start, &format!("`{variable}` is not a variable name")));
            }
            Token::List(items.to_string(), variable.to_string())
        }
        _ => {
            let (variable, value) = argument
                .split_once('=')
                .filter(|(_, value)| !value.starts_with('=') && !value.trim().is_empty())
                .ok_or_else(|| fail(source, start, "<#assign> needs `name = expression`"))?;
            let variable = variable.trim();
            if !is_identifier(variable) {
                return Err(fail(source, start, &format!("`{variable}` is not a variable name")));
            }
            Token::Assign(variable.to_string(), value.trim().to_string())
        }
    };
    Ok((token, end + 1))
}

/// `a.b as item` split at the last ` as ` word.
fn split_last_word<'a>(text: &'a str, word: &str) -> Option<(&'a str, &'a str)> {
    let (before, after) = text.rsplit_once(&format!(" {word} "))?;
    Some((before.trim(), after.trim()))
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        && !name.starts_with('$')
}

/// A line that holds only tags and white space produces no output, as in FreeMarker.
fn strip_tag_lines(tokens: Vec<Token>) -> Vec<Token> {
    // Split text so a newline ends a piece.
    let mut pieces: Vec<Token> = Vec::new();
    for token in tokens {
        match token {
            Token::Text(text) => {
                for part in text.split_inclusive('\n') {
                    pieces.push(Token::Text(part.to_string()));
                }
            }
            other => pieces.push(other),
        }
    }
    let mut out = Vec::new();
    let mut line: Vec<Token> = Vec::new();
    let flush = |line: &mut Vec<Token>, out: &mut Vec<Token>| {
        let tags_only = line.iter().any(Token::is_tag)
            && line
                .iter()
                .all(|token| token.is_tag() || matches!(token, Token::Text(text) if text.trim().is_empty()));
        for token in line.drain(..) {
            if !tags_only || token.is_tag() {
                out.push(token);
            }
        }
    };
    for piece in pieces {
        let ends = matches!(&piece, Token::Text(text) if text.ends_with('\n'));
        line.push(piece);
        if ends {
            flush(&mut line, &mut out);
        }
    }
    flush(&mut line, &mut out);
    out
}

fn js_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string())
}

/// A straight run of text and interpolations, which the generator writes as one `$o.push`: a template literal when
/// it has more than one piece, which quickjs-oxide joins in one allocation (`String.prototype.concat`), instead of a
/// push of each piece joined at the end.
#[derive(Default)]
struct Run {
    pieces: Vec<RunPiece>,
}

enum RunPiece {
    Text(String),
    Expr(String),
}

impl Run {
    fn text(&mut self, text: &str) {
        match self.pieces.last_mut() {
            Some(RunPiece::Text(last)) => last.push_str(text),
            _ => self.pieces.push(RunPiece::Text(text.to_string())),
        }
    }

    fn expr(&mut self, expr: String) {
        self.pieces.push(RunPiece::Expr(expr));
    }

    fn flush(&mut self, out: &mut String) {
        match self.pieces.as_slice() {
            [] => {}
            [RunPiece::Text(text)] => out.push_str(&format!("$o.push({});\n", js_string(text))),
            [RunPiece::Expr(expr)] => out.push_str(&format!("$o.push({expr});\n")),
            pieces => {
                out.push_str("$o.push(`");
                for piece in pieces {
                    match piece {
                        RunPiece::Text(text) => push_template_text(out, text),
                        RunPiece::Expr(expr) => out.push_str(&format!("${{{expr}}}")),
                    }
                }
                out.push_str("`);\n");
            }
        }
        self.pieces.clear();
    }
}

/// `text` as the characters of a template literal: a backslash, a backtick and `$` escaped, and a control character
/// (a carriage return would be read as a newline) as its escape.
fn push_template_text(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '`' => out.push_str("\\`"),
            '$' => out.push_str("\\$"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if u32::from(ch) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(ch))),
            ch => out.push(ch),
        }
    }
}

/// An `<#if>` or `<#list>` being generated.
struct Block {
    list: bool,
    else_seen: bool,
    /// The if's number, for the flag of a chain.
    id: usize,
    /// Where the if starts in the output, and where its first branch's body starts.
    at: usize,
    body: usize,
    /// The if has elseifs, so it is written as a chain ([`generate`]).
    chain: bool,
}

fn generate(tokens: &[Token], escape: Escape, source: &str) -> Result<String, Error> {
    let encode = if escape == Escape::Html { "$h" } else { "$s" };
    let mut out = String::new();
    let mut stack: Vec<Block> = Vec::new();
    let mut lists = 0usize;
    let mut ifs = 0usize;
    let mut run = Run::default();
    for token in tokens {
        match token {
            Token::Text(text) => run.text(text),
            Token::Interp(expr) => {
                check_expression(expr, source)?;
                // a screen the expression renders (`sri.renderSubscreen()`) writes as it runs: in a run of its own it
                // comes after the text before it and before the text after it
                let renders = expr.contains("sri.");
                if renders {
                    run.flush(&mut out);
                }
                run.expr(format!("{encode}({})", line_closed(expr)));
                if renders {
                    run.flush(&mut out);
                }
            }
            Token::Comment => {}
            _ => run.flush(&mut out),
        }
        match token {
            Token::Text(_) | Token::Interp(_) | Token::Comment => {}
            Token::If(_) | Token::List(..) if stack.len() >= MAX_NESTING => {
                // the generated program nests a block (two for a list) for each, which oxc's parser recurses through
                return Err(Error::new(format!(
                    "template: <#if> and <#list> nest deeper than {MAX_NESTING}"
                )));
            }
            // An if with elseifs is written flat, a block for each branch after a flag that one ran, as
            // `{ let $e1 = false; if (a) { $e1 = true; ... } if (!$e1 && (b)) { $e1 = true; ... } if (!$e1) { ... } }`:
            // an `else if` chain nests in the parsed program, and oxc's parser recurses for each (SEC-SCR-82). An if
            // with none is a plain `if` and `else`.
            Token::If(cond) => {
                check_expression(cond, source)?;
                ifs += 1;
                let at = out.len();
                out.push_str(&format!("if ({}) {{\n", line_closed(cond)));
                stack.push(Block {
                    list: false,
                    else_seen: false,
                    id: ifs,
                    at,
                    body: out.len(),
                    chain: false,
                });
            }
            Token::ElseIf(cond) => {
                check_expression(cond, source)?;
                match stack.last_mut() {
                    Some(block) if !block.list && !block.else_seen => {
                        let id = block.id;
                        if !block.chain {
                            // the blocks inside the first branch are closed, so only this if's places move
                            out.insert_str(block.body, &format!("$e{id} = true;\n"));
                            out.insert_str(block.at, &format!("{{\nlet $e{id} = false;\n"));
                            block.chain = true;
                        }
                        out.push_str(&format!(
                            "}}\nif (!$e{id} && ({})) {{\n$e{id} = true;\n",
                            line_closed(cond)
                        ));
                    }
                    _ => {
                        return Err(Error::new(
                            "template: <#elseif> without an open <#if>, or after <#else>",
                        ))
                    }
                }
            }
            Token::Else => match stack.last_mut() {
                Some(block) if !block.list && !block.else_seen => {
                    block.else_seen = true;
                    if block.chain {
                        out.push_str(&format!("}}\nif (!$e{}) {{\n", block.id));
                    } else {
                        out.push_str("} else {\n");
                    }
                }
                _ => return Err(Error::new("template: <#else> without an open <#if>, or twice")),
            },
            Token::EndIf => match stack.pop() {
                Some(block) if !block.list => out.push_str(if block.chain { "}\n}\n" } else { "}\n" }),
                _ => return Err(Error::new("template: </#if> without an open <#if>")),
            },
            Token::List(items, name) => {
                check_expression(items, source)?;
                lists += 1;
                out.push_str(&format!(
                    "{{\nconst $l{lists} = $list({});\nfor (let {name}_index = 0; {name}_index < $l{lists}.length; {name}_index++) {{\nconst {name} = $l{lists}[{name}_index];\nconst {name}_has_next = {name}_index < $l{lists}.length - 1;\n",
                    line_closed(items)
                ));
                stack.push(Block {
                    list: true,
                    else_seen: false,
                    id: lists,
                    at: 0,
                    body: 0,
                    chain: false,
                });
            }
            Token::EndList => match stack.pop() {
                Some(block) if block.list => out.push_str("}\n}\n"),
                _ => return Err(Error::new("template: </#list> without an open <#list>")),
            },
            Token::Assign(name, value) => {
                check_expression(value, source)?;
                out.push_str(&format!("var {name} = {};\n", line_closed(value)));
            }
        }
    }
    run.flush(&mut out);
    if let Some(block) = stack.last() {
        let open = if block.list { "<#list>" } else { "<#if>" };
        return Err(Error::new(format!("template: {open} is not closed")));
    }
    Ok(out)
}

/// `expr` with a newline after it when it may end in a `//` comment, so the code written after it is not part of the
/// comment (a tag's expression is trimmed).
fn line_closed(expr: &str) -> std::borrow::Cow<'_, str> {
    if expr.contains("//") && !expr.ends_with('\n') {
        std::borrow::Cow::Owned(format!("{expr}\n"))
    } else {
        std::borrow::Cow::Borrowed(expr)
    }
}

fn check_expression(expr: &str, _source: &str) -> Result<(), Error> {
    if expr.len() > super::parse::MAX_EXPRESSION {
        return Err(Error::new(format!(
            "template: an expression is longer than {} bytes",
            super::parse::MAX_EXPRESSION
        )));
    }
    super::parse_js(expr).map_err(|err| Error::new(format!("template: {}", err.message())))
}

// ---- unwrap snapshot ----

/// The text of [`unwrap_json`]'s value, as `serde_json` writes it (an object's keys in order, as its map sorts them),
/// written straight from `value` with no tree of its own.
pub fn snapshot_json(value: &Value) -> String {
    let mut out = String::new();
    write_snapshot(value, &mut out);
    out
}

fn write_snapshot(value: &Value, out: &mut String) {
    use std::fmt::Write;
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::I32(number) => {
            let _ = write!(out, "{number}");
        }
        Value::I64(number) => {
            let _ = write!(out, "{number}");
        }
        Value::String(text) => write_json_text(text, out),
        Value::Decimal(number) => write_json_text(&number.to_string(), out),
        Value::Date(date) => write_json_text(&date.strftime("%Y-%m-%d").to_string(), out),
        Value::Time(time) => write_json_text(&time.strftime("%H:%M:%S").to_string(), out),
        Value::List(items) => write_snapshot_items(items, out),
        Value::Map(entries) => write_snapshot_entries(entries, out),
        Value::Object(_) => {
            if let Some(entries) = super::value_map(value) {
                write_snapshot_entries(&entries, out);
            } else if let Some(items) = super::value_items(value) {
                write_snapshot_items(&items, out);
            } else {
                tracing::warn!("a host object is not part of a locked-down template snapshot and was dropped");
                out.push_str("null");
            }
        }
        // a float, a time stamp and bytes as `serde_json` writes their JSON
        other => out.push_str(&moqui_lib::json::to_json(other).to_string()),
    }
}

fn write_snapshot_items(items: &[Value], out: &mut String) {
    out.push('[');
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        write_snapshot(item, out);
    }
    out.push(']');
}

fn write_snapshot_entries(entries: &moqui_lib::object::ValueMap, out: &mut String) {
    let write = |out: &mut String, index: usize, key: &str, item: &Value| {
        if index > 0 {
            out.push(',');
        }
        write_json_text(key, out);
        out.push(':');
        write_snapshot(item, out);
    };
    out.push('{');
    if entries.keys().is_sorted() {
        for (index, (key, item)) in data_entries(entries).enumerate() {
            write(out, index, key, item);
        }
    } else {
        let mut sorted: Vec<(&String, &Value)> = data_entries(entries).collect();
        sorted.sort_unstable_by(|left, right| left.0.cmp(right.0));
        for (index, (key, item)) in sorted.into_iter().enumerate() {
            write(out, index, key, item);
        }
    }
    out.push('}');
}

/// `text` as a JSON string, escaped as `serde_json` escapes it.
fn write_json_text(text: &str, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.reserve(text.len() + 2);
    out.push('"');
    let mut start = 0;
    for (at, byte) in text.bytes().enumerate() {
        let escape = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0x08 => "\\b",
            0x0c => "\\f",
            0x00..=0x1f => "",
            _ => continue,
        };
        out.push_str(&text[start..at]);
        if escape.is_empty() {
            out.push_str("\\u00");
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0xf)]));
        } else {
            out.push_str(escape);
        }
        start = at + 1;
    }
    out.push_str(&text[start..]);
    out.push('"');
}

/// The plain projection of a value: strings, booleans and numbers pass through, a decimal is a
/// string, timestamps are text, an entity value is its field map and an entity list is a list of
/// those. Anything else (`ec`, `sri`, finds) is dropped.
pub fn unwrap_json(value: &Value) -> serde_json::Value {
    unwrap_json_with(value, &|number| number.to_string())
}

/// [`unwrap_json`] with the text `decimal` writes of each decimal.
pub(crate) fn unwrap_json_with(
    value: &Value,
    decimal: &dyn Fn(&moqui_lib::format::Decimal) -> String,
) -> serde_json::Value {
    use serde_json::Value as Json;
    match value {
        Value::Decimal(number) => Json::String(decimal(number)),
        // A date and a time are their own text, as Java's `toString`, so the template formats them with no zone.
        Value::Date(date) => Json::String(date.strftime("%Y-%m-%d").to_string()),
        Value::Time(time) => Json::String(time.strftime("%H:%M:%S").to_string()),
        Value::List(items) => Json::Array(items.iter().map(|item| unwrap_json_with(item, decimal)).collect()),
        Value::Map(entries) => Json::Object(
            data_entries(entries)
                .map(|(key, item)| (key.clone(), unwrap_json_with(item, decimal)))
                .collect(),
        ),
        Value::Object(_) => {
            if let Some(entries) = super::value_map(value) {
                Json::Object(
                    entries
                        .iter()
                        .map(|(key, item)| (key.clone(), unwrap_json_with(item, decimal)))
                        .collect(),
                )
            } else if let Some(items) = super::value_items(value) {
                Json::Array(items.iter().map(|item| unwrap_json_with(item, decimal)).collect())
            } else {
                tracing::warn!("a host object is not part of a locked-down template snapshot and was dropped");
                Json::Null
            }
        }
        other => moqui_lib::json::to_json(other),
    }
}

// ---- locked-down context ----

/// `$scope(json)` is the reader of one render's snapshot names: a name of the global object is that global, any other
/// is the snapshot's value, and a name the snapshot does not have is null.
pub(super) const SANDBOX_PRELUDE: &str = r#"
globalThis.$scope = (data) => {
    const d = JSON.parse(data);
    if (d === null || typeof d !== "object") throw new TypeError("a template snapshot is not an object");
    return (k) => k in globalThis ? globalThis[k] : (d[k] === undefined ? null : d[k]);
};
"#;

/// Freeze the global object, every object reachable from it, and the built-ins that no global names (the iterator,
/// generator and async function prototypes, `%TypedArray%`).
pub(super) const SANDBOX_LOCKDOWN: &str = r#"
(() => {
    const seen = new Set();
    const freeze = (o) => {
        if (o === null || (typeof o !== "object" && typeof o !== "function") || seen.has(o)) return;
        seen.add(o);
        Object.freeze(o);
        for (const key of Reflect.ownKeys(o)) {
            const d = Object.getOwnPropertyDescriptor(o, key);
            if (!d) continue;
            if ("value" in d) freeze(d.value);
            if (d.get) freeze(d.get);
            if (d.set) freeze(d.set);
        }
        freeze(Object.getPrototypeOf(o));
    };
    // An engine without one of these (iterator helpers, `Iterator.from`) leaves it out.
    const hidden = [
        () => [][Symbol.iterator](), () => new Map().entries(), () => new Set().values(), () => ""[Symbol.iterator](),
        () => /a/[Symbol.matchAll]("a"), () => function* () {}, () => async function () {}, () => async function* () {},
        () => (function* () {})(), () => (async function* () {})(), () => Int8Array,
        () => [].values().map((x) => x), () => Iterator.from({ next() {} }),
        () => Object.getOwnPropertyDescriptor(Function.prototype, "caller").get,
        () => (function () { "use strict"; return Object.getOwnPropertyDescriptor(arguments, "callee").get; })(),
    ];
    // A template has no use for promises, and a job one queues is never run (SEC-SCR-83): the constructor goes, frozen
    // first, since an async function still reaches its prototype.
    freeze(Promise);
    delete globalThis.Promise;
    freeze(globalThis);
    for (const make of hidden) {
        let item;
        try { item = make(); } catch (e) { continue; }
        freeze(item);
    }
})();
"#;

/// Texts by key for `t(key)` in a locked render: a theme package's `locales/` for the view's locale (`script/theme`).
pub(crate) type Texts = std::collections::HashMap<String, String>;

thread_local! {
    /// The next live template run writes its output through `sri.write` ([`writing`]).
    static WRITE_THROUGH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `render` with the first live template it runs writing its output to the screen render as it goes, instead of
/// returning it (docs/ui/Screen-Output.md): a screen's `text` element, whose output is written anyway. A template that
/// one renders for its value (`sri.renderTextValue`, an `<#assign>` of a call) is not the first and returns its output.
pub(crate) fn writing<R>(render: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            WRITE_THROUGH.with(|cell| cell.set(self.0));
        }
    }
    let _restore = Restore(WRITE_THROUGH.with(|cell| cell.replace(true)));
    render()
}

/// `sri.takeTemplateWrite()`, the live template prelude's question: whether this template writes through, which only
/// the first to ask after [`writing`] does.
pub(crate) fn take_write_through() -> bool {
    WRITE_THROUGH.with(|cell| cell.replace(false))
}

thread_local! {
    static LOCKED_TEXTS: RefCell<Option<Arc<Texts>>> = const { RefCell::new(None) };
}

/// The locked renderers' `format(value, pattern)`: `value` is the snapshot's text, number or flag
/// (anything else is null).
pub(super) fn format_snapshot_value(value: Value, pattern: Option<&str>) -> Result<String, Error> {
    let host = match value {
        // The snapshot sends decimals and dates as text, so the pattern says which it is: a date pattern reads a
        // date or time stamp, a number pattern a number. (Digits alone are also epoch milliseconds to the date
        // parser, so trying it first would print a quantity as a date.)
        Value::String(text) => match pattern.filter(|pattern| !pattern.is_empty()) {
            // A date alone (`yyyy-MM-dd`) is a date, formatted with no time zone shift, as Java formats a Date.
            Some(pattern) if crate::l10n::is_date_pattern(pattern) => {
                let trimmed = text.trim();
                let date_only = matches!(trimmed.as_bytes(), [_, _, _, _, b'-', _, _, b'-', _, _]);
                date_only
                    .then(|| moqui_lib::object::parse_date(trimmed).map(Value::Date))
                    .flatten()
                    .or_else(|| crate::l10n::parse_timestamp(&text))
                    .unwrap_or(Value::String(text))
            }
            Some(_) => text
                .trim()
                .parse::<moqui_lib::format::Decimal>()
                .map(Value::Decimal)
                .unwrap_or(Value::String(text)),
            // No pattern: epoch millis text is the time stamp it was, as `ec.l10n.format` reads it.
            None => crate::l10n::epoch_millis_text(&text)
                .map(|millis| moqui_lib::object::basic_convert(&Value::I64(millis), "Timestamp").value)
                .unwrap_or(Value::String(text)),
        },
        other => other,
    };
    crate::l10n::format_value(&host, pattern)
}

/// `t(key)`: the render's text for `key`, or the key itself when the theme has none (so a missing
/// text shows, as the key, rather than nothing); empty for a key that is not a string (`None`).
pub(super) fn snapshot_text(key: Option<String>) -> String {
    let Some(key) = key else {
        return String::new();
    };
    LOCKED_TEXTS.with(|texts| {
        texts
            .borrow()
            .as_ref()
            .and_then(|texts| texts.get(&key).cloned())
            .unwrap_or(key)
    })
}

fn render_locked(compiled: &Arc<str>, json: &str) -> Result<String, Error> {
    render_locked_until(compiled, json, Instant::now() + LOCKED_TIME_LIMIT, LOCKED_MEMORY_LIMIT)
}

/// The locked renderer's own budgets: a theme's operator limits may lower them, never raise them.
pub(crate) const LOCKED_BUDGET: (Duration, usize) = (LOCKED_TIME_LIMIT, LOCKED_MEMORY_LIMIT);

/// Render `source` (HTML escaped) in the locked-down renderer with `json` as its snapshot and `texts` for `t(key)`,
/// stopped at `deadline` and with at most `memory` bytes for the sandbox, each capped at the renderer's own limits. The
/// theme adapter calls this for each layout, section and block, with the page's deadline, its operator's memory and the
/// package's texts for the view's locale (`script/theme`).
///
/// # Errors
///
/// Returns an error when the template does not compile, throws, or runs past its deadline or memory.
pub(crate) fn render_locked_bounded(
    source: &str,
    json: &str,
    texts: &Arc<Texts>,
    deadline: Instant,
    memory: usize,
) -> Result<String, Error> {
    let compiled = compiled(source, Escape::Html, Scope::Snapshot)?;
    let deadline = deadline.min(Instant::now() + LOCKED_TIME_LIMIT);
    let _texts = TextsSet::new(texts);
    // the least is 1 byte (every allocation fails), never 0
    render_locked_until(&compiled, json, deadline, memory.clamp(1, LOCKED_MEMORY_LIMIT))
}

/// The texts of `t(key)` for one locked render, put back as they were when it ends however it ends (an error or a
/// panic too), so a render's texts never reach the next render on the thread.
struct TextsSet(Option<Arc<Texts>>);

impl TextsSet {
    fn new(texts: &Arc<Texts>) -> Self {
        Self(LOCKED_TEXTS.with(|cell| cell.replace(Some(Arc::clone(texts)))))
    }
}

impl Drop for TextsSet {
    fn drop(&mut self) {
        let previous = self.0.take();
        LOCKED_TEXTS.with(|cell| *cell.borrow_mut() = previous);
    }
}

fn render_locked_until(compiled: &Arc<str>, json: &str, deadline: Instant, memory: usize) -> Result<String, Error> {
    super::oxide::templates::render_locked(compiled, json, deadline, memory)
}

#[cfg(test)]
mod tests;
