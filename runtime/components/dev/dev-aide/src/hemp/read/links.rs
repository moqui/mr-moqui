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

//! The links of an item both ways (`get#HempLinks`), the live links and tags that name a file or its items (what a
//! whole file's delete is refused by), and a board's `hemp:` links.

use super::*;

// hemp: dev-aide:outline/Statements dev-aide:outline/BusinessCase dev-aide:outline/Experience
pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_links), get_links)
}

/// The id of the item a node is in: the nearest of it and its ancestors with an id (an actor's from its name), `None`
/// for the file.
fn owner_id(outline: &OutlineNode, path: &[usize]) -> Option<String> {
    for depth in (1..=path.len()).rev() {
        let node = crate::hemp::at_path(outline, &path[..depth])?;
        if let Some(id) = node.attr("id") {
            return Some(id.to_string());
        }
        if node.name == "actor" {
            return node.attr("name").map(hemp::actor_id);
        }
    }
    None
}

/// The `hemp:` links of a board's text (Excalidraw JSON), each reference as written there (with its component).
fn board_references(text: &str) -> Vec<Reference> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("\"hemp:") {
        rest = &rest[at + "\"hemp:".len()..];
        let end = rest.find('"').unwrap_or(rest.len());
        if let Some(reference) = Reference::parse(&rest[..end]).filter(|reference| reference.component.is_some()) {
            found.push(reference);
        }
        rest = &rest[end..];
    }
    found
}

/// Every live link in the HEMP files and boards of the sets in scope that names a reference `matches` takes (with its
/// component): a `<link ref>`, an activity's `detail` and `actors`, a board's `hemp:` link; but in the files `skip`
/// takes (by component and path under `hemp/`). Each as type, from (the item or file it is under), its summary,
/// component, path and line. A tombstone's links are not counted: they are not its item's any more.
///
/// # Errors
///
/// Returns an error when a board cannot be read.
pub(crate) fn incoming_links(
    context: &Context,
    catalog: &Catalog<'_>,
    matches: &dyn Fn(&Reference) -> bool,
    skip: &dyn Fn(&str, &str) -> bool,
) -> Result<Vec<Json>, LibError> {
    let mut incoming: Vec<Json> = Vec::new();
    let now = crate::hemp::changed::Now::default();
    for other in &catalog.sets {
        for file in crate::hemp::hemp_files(other) {
            if skip(&other.component, &file) {
                continue;
            }
            if file.ends_with(".excalidraw") {
                let Some(loaded) = read_file(context, other, &file)? else {
                    continue;
                };
                if board_references(&loaded.text).iter().any(matches) {
                    incoming.push(json!({
                        "type": "drawn", "from": format!("{}:{}", other.component, crate::hemp::file_ref(&file)),
                        "summary": "", "component": other.component, "path": other.relative(&file),
                    }));
                }
                continue;
            }
            let Some(outline) = catalog.outline(&other.component, &file) else {
                continue;
            };
            let mut stack = vec![&*outline];
            while let Some(node) = stack.pop() {
                // a tombstone keeps its content, hidden: its links are not the item's links any more
                if node.attr("removed") == Some("true") {
                    continue;
                }
                stack.extend(node.children.iter());
                let mut named: Vec<(&str, Option<Reference>)> = Vec::new();
                if node.name == "link" {
                    named.push((
                        node.attr("type").unwrap_or_default(),
                        node.attr("ref").and_then(|value| qualified(value, &other.component)),
                    ));
                } else if node.name == "activity" || node.attr("actors").is_some() {
                    named.push((
                        "detail",
                        node.attr("detail").and_then(|value| qualified(value, &other.component)),
                    ));
                    for token in node.attr("actors").unwrap_or_default().split_whitespace() {
                        let (owner, name) = token.split_once(':').unwrap_or((&other.component, token));
                        named.push((
                            "actors",
                            Some(Reference {
                                component: Some(owner.to_string()),
                                path: "actors".into(),
                                id: Some(hemp::actor_id(name)),
                            }),
                        ));
                    }
                }
                for (kind, reference) in named {
                    let Some(reference) = reference.filter(|reference| matches(reference)) else {
                        continue;
                    };
                    let from = Reference {
                        component: Some(other.component.clone()),
                        path: crate::hemp::file_ref(&file).to_string(),
                        id: owner_id(&outline, &node.path),
                    };
                    incoming.push(json!({
                        "type": kind, "from": from.to_string(), "summary": catalog.summary(&from),
                        "component": other.component, "path": other.relative(&file), "line": node.line,
                        "changed": now.differs(catalog, node.attr(PIN), &reference),
                    }));
                }
            }
        }
    }
    Ok(incoming)
}

/// The references after each `hemp:` of `text` (a tag's, or a board's link), each with its 1-based line: words of
/// reference characters separated by spaces or commas, on its line.
pub(crate) fn tagged_references(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    if !text.contains("hemp:") {
        return found;
    }
    for (at, line) in text.lines().enumerate() {
        let mut rest = line;
        while let Some(start) = rest.find("hemp:") {
            rest = &rest[start + "hemp:".len()..];
            for word in rest.split(|ch: char| ch.is_whitespace() || ch == ',') {
                if word.is_empty() {
                    continue;
                }
                let end = word
                    .char_indices()
                    .find(|(_, ch)| !(ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.' | ':' | '/' | '#')))
                    .map_or(word.len(), |(end, _)| end);
                if end == 0 {
                    break;
                }
                found.push((at + 1, word[..end].to_string()));
                if end < word.len() {
                    break;
                }
            }
        }
    }
    found
}

/// The references of the tags in `text`, the text of the implementation file `file`, each with its 1-based line: a page's
/// as the index reads them, without its code samples, any other file's by [`tagged_references`].
pub(crate) fn file_tags(file: &str, text: &str) -> Vec<(usize, String)> {
    if !file.ends_with(".md") {
        return tagged_references(text);
    }
    moqui_devkit::index::hemp::tag_lines(file, text)
        .into_iter()
        .flat_map(|(line, references)| {
            let line = usize::try_from(line).unwrap_or(usize::MAX);
            references
                .into_iter()
                .map(move |reference| (line, reference.to_string()))
        })
        .collect()
}

/// The implementation files whose tags name one of the HEMP items `index_ids` (their index ids, `kind:` and the
/// reference), as `path:line`: from the index for an indexed set when it is built, else (a worktree's set, an index
/// not built) from a scan of the set's component, bounded as the rename's scan is.
pub(crate) fn tags_naming(context: &Context, set: &Set, index_ids: &[String]) -> Vec<String> {
    if index_ids.is_empty() {
        return Vec::new();
    }
    if !set.indexed || !moqui_devkit::index::is_built(&context.factory) {
        let wanted: HashSet<&str> = index_ids
            .iter()
            .filter_map(|id| id.split_once(':').map(|(_, reference)| reference))
            .collect();
        let mut found = Vec::new();
        for path in crate::hemp::links::scan_tags(&set.component_dir(), &set.hemp_dir()) {
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            for (line, reference) in file_tags(&path.to_string_lossy(), &text) {
                if wanted.contains(reference.as_str()) {
                    found.push(format!("{}:{line}", path.display()));
                }
            }
        }
        return found;
    }
    use moqui_devkit::autodoc::source::{DbSource, DocIndex};
    let source = DbSource::new(std::sync::Arc::clone(&context.factory));
    let ids: Vec<&str> = index_ids.iter().map(String::as_str).collect();
    match source.refs_of_type_ids(&ids, moqui_devkit::index::Direction::In, "hemp-tag") {
        Ok(entries) => entries
            .into_iter()
            .map(|entry| format!("{}:{}", entry.path, entry.line))
            .collect(),
        Err(err) => {
            tracing::error!("HEMP: the tags naming {} were not read: {err}", set.component);
            Vec::new()
        }
    }
}

/// `get#HempLinks`: the links of a HEMP item or file `reference` both ways (§3.3): `outgoing`, its own (an activity's
/// actors and detailed story, and its `<link>`s), `incoming`, every link in the HEMP files and boards of the sets in
/// scope that names it, and `tags`, the implementation files whose tag names it (from the index, for an indexed set).
fn get_links(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let (set, path, id) = crate::hemp::links::item_of(&context, parameters)?;
    let target = Reference {
        component: Some(set.component.clone()),
        path: crate::hemp::file_ref(&path).to_string(),
        id: id.clone(),
    };
    let catalog = Catalog::new(&context, &set);
    let mut outgoing: Vec<Json> = Vec::new();
    if let Some(outline) = catalog.outline(&set.component, &path) {
        let node = match &id {
            Some(id) => crate::hemp::find_id(&outline, id),
            None => Some(&*outline),
        };
        if let Some(node) = node {
            if node.name == "activity" || node.attr("actors").is_some() {
                for token in node.attr("actors").unwrap_or_default().split_whitespace() {
                    let (owner, name) = token.split_once(':').unwrap_or((&set.component, token));
                    outgoing.push(json!({
                        "type": "actors", "attribute": "actors", "target": token,
                        "reference": format!("{owner}:actors#{}", hemp::actor_id(name)),
                        "summary": catalog.actor_name(&set.component, token),
                    }));
                }
                if let Some(detail) = node.attr("detail").filter(|detail| !detail.trim().is_empty()) {
                    let reference = qualified(detail, &set.component);
                    outgoing.push(json!({
                        "type": "detail", "attribute": "detail", "target": detail,
                        "reference": reference.as_ref().map(ToString::to_string).unwrap_or_default(),
                        "summary": reference.as_ref().map(|r| catalog.summary(r)).unwrap_or_default(),
                    }));
                }
            }
            outgoing.extend(link_rows(&catalog, node, &set.component));
        }
    }
    let incoming = incoming_links(&context, &catalog, &|reference| reference == &target, &|_, _| false)?;
    let mut tags: Vec<Json> = Vec::new();
    if set.indexed && moqui_devkit::index::is_built(&context.factory) {
        use moqui_devkit::autodoc::source::{DbSource, DocIndex};
        let source = DbSource::new(std::sync::Arc::clone(&context.factory));
        let kind = match &id {
            Some(_) => catalog
                .outline(&set.component, &path)
                .and_then(|outline| crate::hemp::links::kind_in(&outline, id.as_deref())),
            None => registry::file_of_path(&path).map(|file| file.kind),
        };
        if let Some(kind) = kind {
            let index_id = target.index_id(kind, &set.component);
            match source.refs_of_type(&index_id, moqui_devkit::index::Direction::In, "hemp-tag") {
                Ok(entries) => tags.extend(
                    entries
                        .into_iter()
                        .map(|entry| json!({"path": entry.path, "line": entry.line, "from": entry.from})),
                ),
                Err(err) => tracing::error!("HEMP links: the tags of {index_id} were not read: {err}"),
            }
        }
    }
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("reference".into(), Value::string(target.to_string()));
    // the item's file as read, which a Links dialog gives back with its write
    out.insert("hash".into(), Value::string(hash_of(&context, &set, &path)));
    out.insert("summary".into(), Value::string(catalog.summary(&target)));
    out.insert("outgoing".into(), json_value(&outgoing));
    out.insert("incoming".into(), json_value(&incoming));
    out.insert("tags".into(), json_value(&tags));
    Ok(out)
}
