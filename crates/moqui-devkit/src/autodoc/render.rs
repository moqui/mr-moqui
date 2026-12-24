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

//! A doc's text from its template (plans/archive/Autodoc.md, "Templates"): the template of its kind, from the first template
//! directory that has one, else the framework's; run as a trusted fancy template (`.fancy`, not `.md.fancy`, which makes
//! HTML) with the doc's data as its names. The framework's are the program's own, as the screen macro modules are, not
//! those of the runtime being documented: `moqui autodoc` runs nothing of a project it reads.

use moqui_core::built_in::framework_text;
use moqui_core::context::ExecutionContextFactory;
use moqui_core::script::template::{renderer_by_class, TemplateRegistry};
use moqui_lib::error::Error;
use serde_json::Value as Json;

use super::plan::{DocKind, Page};
use super::Options;

/// The template a doc is made with.
pub(super) fn template_of(page: &Page) -> &'static str {
    match page {
        Page::Root => "Index.fancy",
        Page::TypeIndex(_) => "TypeIndex.fancy",
        Page::Package(DocKind::Entity, _) => "EntityPackage.fancy",
        Page::Package(DocKind::Service, _) => "ServiceDirectory.fancy",
        Page::Package(_, _) => "ScreenDirectory.fancy",
        Page::Artifact(DocKind::Entity, _) => "Entity.fancy",
        Page::Artifact(DocKind::Service, _) => "Service.fancy",
        Page::Artifact(_, _) => "Screen.fancy",
        Page::File(DocKind::Service, _) => "ServiceFile.fancy",
        Page::File(DocKind::Eca, _) => "EcaFile.fancy",
        Page::File(_, _) => "RestFile.fancy",
    }
}

/// The framework's template `name`, by its path in the framework component.
fn built_in(name: &str) -> Option<&'static str> {
    [
        "template/autodoc/Index.fancy",
        "template/autodoc/TypeIndex.fancy",
        "template/autodoc/EntityPackage.fancy",
        "template/autodoc/ServiceDirectory.fancy",
        "template/autodoc/ScreenDirectory.fancy",
        "template/autodoc/Entity.fancy",
        "template/autodoc/Service.fancy",
        "template/autodoc/Screen.fancy",
        "template/autodoc/ServiceFile.fancy",
        "template/autodoc/EcaFile.fancy",
        "template/autodoc/RestFile.fancy",
    ]
    .into_iter()
    .find(|path| path.rsplit('/').next() == Some(name))
}

/// The location of the template `name` in the first of the options' directories that has it.
fn locate(factory: &ExecutionContextFactory, options: &Options, name: &str) -> Option<String> {
    for dir in &options.template_dirs {
        let location = format!("{}/{name}", dir.trim_end_matches('/'));
        if factory
            .resource()
            .get(&location)
            .ok()
            .is_some_and(|resource| resource.exists())
        {
            return Some(location);
        }
    }
    None
}

/// The template `name` run over `data`, its blank lines kept to one between blocks and one newline at its end.
pub(super) fn render(
    factory: &ExecutionContextFactory,
    options: &Options,
    name: &str,
    data: &Json,
) -> Result<String, Error> {
    let value = moqui_lib::json::from_json(data);
    let (from, text) = match locate(factory, options, name) {
        Some(location) => {
            let text = TemplateRegistry::of(factory).render_location(factory, &location, Some(&value));
            (location, text)
        }
        None => {
            let path = built_in(name).ok_or_else(|| Error::new(format!("there is no Autodoc template {name}")))?;
            let renderer = renderer_by_class("fancy").ok_or_else(|| Error::new("no fancy template renderer"))?;
            let text = framework_text(path).and_then(|source| renderer.render(source, Some(&value)));
            (path.to_string(), text)
        }
    };
    let text = text.map_err(|err| Error::new(format!("{from}: {err}")))?;
    Ok(tidy(&text))
}

/// Trailing spaces off, runs of blank lines as one and a blank line before a heading, a table or a fence that follows
/// text (outside fenced code), one newline at the end: the templates need not count their blank lines.
pub(super) fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    let mut fence: Option<String> = None;
    for line in text.lines() {
        let trimmed = line.trim_end();
        let marker = trimmed.trim_start();
        if let Some(open) = &fence {
            if marker.starts_with(open.as_str())
                && marker.trim_start_matches(open.chars().next().unwrap_or('`')).is_empty()
            {
                fence = None;
            }
            out.push_str(trimmed);
            out.push('\n');
            continue;
        }
        let opens_fence = marker.starts_with("```") || marker.starts_with("~~~");
        if opens_fence {
            let ch = marker.chars().next().unwrap_or('`');
            fence = Some(marker.chars().take_while(|c| *c == ch).collect());
        }
        let block = opens_fence || is_heading(marker) || (marker.starts_with('|') && !last_line(&out).starts_with('|'));
        if block && !out.is_empty() && !out.ends_with("\n\n") {
            out.push('\n');
        }
        if trimmed.is_empty() {
            blank += 1;
            if blank > 1 || out.is_empty() {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(trimmed);
        out.push('\n');
    }
    while out.ends_with("\n\n") {
        out.pop();
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// A Markdown heading: one to six `#` and a space.
fn is_heading(line: &str) -> bool {
    let hashes = line.chars().take_while(|ch| *ch == '#').count();
    (1..=6).contains(&hashes) && line[hashes..].starts_with(' ')
}

/// The last line written.
fn last_line(out: &str) -> &str {
    out.trim_end_matches('\n').rsplit('\n').next().unwrap_or_default()
}
