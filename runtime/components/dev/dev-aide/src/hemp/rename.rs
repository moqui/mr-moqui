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

//! Rename and Move (plans/archive/Dev-HEMP.md §3.2, H28): a file's name is its artifact's identity, so renaming a
//! story, an outline or any HEMP file, or moving it to another component, rewrites every link and tag that names it or
//! its items (in the HEMP files and boards of every set in scope, and the implementation files' tags) in one change
//! set, and leaves an alias: the file's root records where it was (`was`), and the index reads each item as having been
//! there with its id. A file named for another artifact (`analysis/<Story>`, `scenario/<Story>`, `review/<Story>`,
//! `experience/<Actor>`) is renamed with it, and the images beside an outline or a graphic design and an outline's
//! layout sketches, which are found by its name, go with it. Renaming an actor rewrites every `actors` attribute and
//! every link and tag that names it, and records its earlier id. The pin of each link that matched its activity is
//! renewed with it ([`super::changes::commit_moved`]), so a rename leaves no link "changed since" that was not.

use std::collections::BTreeSet;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::{self, registry, Reference};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::{Locator, Op, OutlineNode};

use super::changes::{self, FileChange};
use super::links::{moved_page, rewrite_xml, Remap};
use super::outline::images::{beside, move_beside, moves, KEPT};
use super::{apply, outline_of, qualified, read_file, set_of, written};
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

// hemp: dev-aide:outline/Actors dev-aide:process/ChangeSetCommit
pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(move_file), move_file)?;
    registry.service_function(moqui_core::service_location!(rename_actor), rename_actor)
}

/// The directories whose files are named for a story, and renamed with it.
const NAMED_FOR_STORY: &[&str] = &["analysis", "scenario", "review"];

/// The index ids of a HEMP file and its items (`story:my-site:story/X`, `activity:my-site:story/X#a1`), for the tags
/// that name them.
pub(crate) fn index_ids(outline: &OutlineNode, file: &Reference) -> Vec<String> {
    let component = file.component.clone().unwrap_or_default();
    let mut ids = Vec::new();
    if let Some(kind) = registry::file_of_root(&outline.name) {
        ids.push(file.index_id(kind.kind, &component));
    }
    let mut stack = vec![outline];
    while let Some(node) = stack.pop() {
        for child in &node.children {
            if let Some(item) = registry::item_of_element(&outline.name, &child.name) {
                let id = match item.prefix {
                    None => child.attr("name").map(hemp::actor_id),
                    Some(_) => child.attr("id").map(str::to_string),
                };
                if let Some(id) = id {
                    ids.push(
                        Reference {
                            id: Some(id),
                            ..file.clone()
                        }
                        .index_id(item.kind, &component),
                    );
                }
            }
            stack.push(child);
        }
    }
    ids
}

/// `text`, a HEMP XML file moving from `from` (a file reference with its component) to `to`: its root records where it
/// was (`was`, a list after a second move), and when the component changes, each reference in it is read in the old
/// component and written for the new one (`story/X` becomes `old:story/X`, `new:story/Y` becomes `story/Y`), an actor of
/// the old component staying bare (the move adds it to the new component's actors). The actor ids of the new
/// component it names bare.
pub(crate) fn moved_text(text: &str, from: &Reference, to: &Reference) -> Result<(String, BTreeSet<String>), LibError> {
    let from_component = from.component.clone().unwrap_or_default();
    let to_component = to.component.clone().unwrap_or_default();
    let outline = outline_of(text)?;
    let mut ops = Vec::new();
    let mut actors = BTreeSet::new();
    let mut was: Vec<String> = outline
        .attr("was")
        .unwrap_or_default()
        .split_whitespace()
        .map(|alias| {
            qualified(alias, &from_component).map_or_else(|| alias.to_string(), |r| written(&r, &to_component))
        })
        .collect();
    was.push(written(from, &to_component));
    ops.push(Op::SetAttribute {
        at: Locator::Path(Vec::new()),
        name: "was".into(),
        value: was.join(" "),
    });
    let requalify = |value: &str| -> Option<String> {
        let moved = qualified(value, &from_component).map(|r| written(&r, &to_component))?;
        (moved != value).then_some(moved)
    };
    let names = registry::file_of_root(&outline.name).and_then(|file| file.names);
    if from_component != to_component {
        if let Some(name) = names.filter(|name| *name != "actor") {
            if let Some(value) = outline.attr(name).and_then(requalify) {
                ops.push(Op::SetAttribute {
                    at: Locator::Path(Vec::new()),
                    name: name.to_string(),
                    value,
                });
            }
        }
    }
    if names == Some("actor") {
        if let Some(actor) = outline.attr("actor").filter(|actor| !actor.contains(':')) {
            actors.insert(actor.to_string());
        }
    }
    let mut stack = vec![&outline];
    while let Some(node) = stack.pop() {
        stack.extend(node.children.iter());
        let at = || Locator::Path(node.path.clone());
        if from_component != to_component {
            if let Some(value) = moved_page(node, &from_component, &to_component) {
                ops.push(Op::SetAttribute {
                    at: at(),
                    name: "file".into(),
                    value,
                });
            }
            for name in ["ref", "detail"] {
                let applies = (name == "ref" && node.name == "link") || (name == "detail" && node.name == "activity");
                if let Some(value) = node.attr(name).filter(|_| applies).and_then(requalify) {
                    ops.push(Op::SetAttribute {
                        at: at(),
                        name: name.to_string(),
                        value,
                    });
                }
            }
            // an item's earlier references are read in its file's component too (an actor's are ids, never moved)
            if let Some(item_was) = node
                .attr("was")
                .filter(|_| !node.path.is_empty() && node.name != "actor")
            {
                let moved: Vec<String> = item_was
                    .split_whitespace()
                    .map(|alias| requalify(alias).unwrap_or_else(|| alias.to_string()))
                    .collect();
                let joined = moved.join(" ");
                if joined != item_was.split_whitespace().collect::<Vec<_>>().join(" ") {
                    ops.push(Op::SetAttribute {
                        at: at(),
                        name: "was".into(),
                        value: joined,
                    });
                }
            }
        }
        if matches!(node.name.as_str(), "activity" | "step") {
            if let Some(tokens) = node.attr("actors") {
                let moved: Vec<String> = tokens
                    .split_whitespace()
                    .map(|token| match token.split_once(':') {
                        Some((owner, name)) if owner == to_component => name.to_string(),
                        _ => token.to_string(),
                    })
                    .collect();
                actors.extend(
                    moved
                        .iter()
                        .filter(|token| !token.contains(':'))
                        .map(|token| hemp::actor_id(token)),
                );
                let joined = moved.join(" ");
                if joined != tokens {
                    ops.push(Op::SetAttribute {
                        at: at(),
                        name: "actors".into(),
                        value: joined,
                    });
                }
            }
        }
    }
    Ok((apply(text, &ops)?, actors))
}

/// One file of a rename: where it was and where it goes, both under `hemp/`.
struct Moving {
    from_path: String,
    to_path: String,
    loaded: super::Loaded,
}

/// `move#HempFile`: a HEMP file renamed (`name`) or moved to another component (`toComponent`), with the files named
/// for it, in one change set (§3.2): every link and tag to it or its items rewritten, its root's `was` the alias, an
/// actor its stories name added to the new component's actors. The answer's `reference` names it now; `skipped` names
/// the files that name it which the user may not write (an upstream file under the lock), where the alias keeps the
/// old link resolving.
fn move_file(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let from_set = set_of(&context, parameters)?;
    let written_path = text(parameters, "path");
    let written_path = written_path.trim().trim_start_matches('/');
    let path = if written_path.ends_with(".xml") || written_path.ends_with(".excalidraw") {
        written_path.to_string()
    } else {
        format!("{written_path}.xml")
    };
    let kind = registry::file_of_path(&path).ok_or_else(|| LibError::new(format!("{path} is no HEMP file")))?;
    let registry::Place::Dir(_) = kind.place else {
        return Err(LibError::new(format!("{path} has a fixed name: it is not renamed")));
    };
    let (dir, old_name) = path
        .rsplit_once('/')
        .ok_or_else(|| LibError::new(format!("{path} is no HEMP file")))?;
    let extension = if path.ends_with(".excalidraw") {
        "excalidraw"
    } else {
        "xml"
    };
    let old_name = old_name.trim_end_matches(&format!(".{extension}")).to_string();
    let new_name = match text(parameters, "name") {
        name if name.trim().is_empty() => old_name.clone(),
        name => name.trim().to_string(),
    };
    if !super::valid_name(&new_name) {
        return Err(LibError::new(format!(
            "{new_name} is no file name: letters, digits, - and _"
        )));
    }
    let kept = KEPT.iter().find(|kept| kept.dir == dir && extension == "xml");
    if let Some(why) = kept.and_then(|kept| super::image_name_refusal(&new_name, kept.what)) {
        return Err(LibError::new(why));
    }
    let to_set = match text(parameters, "toComponent") {
        component if component.is_empty() => from_set.clone(),
        component => super::find_set(&context, &component, &text(parameters, "toRootId"))?,
    };
    if new_name == old_name && to_set == from_set {
        return Err(LibError::new("give the file a new name or another component"));
    }
    let loaded = super::require_file(&context, &from_set, &path)?;
    super::check_hash(
        parameters,
        "hash",
        &loaded,
        &format!("{}:{}", from_set.component, super::file_ref(&path)),
    )?;
    let mut moving = vec![Moving {
        from_path: path.clone(),
        to_path: format!("{dir}/{new_name}.{extension}"),
        loaded,
    }];
    // the files named for a story move with it
    if kind.kind == "story" {
        for named in NAMED_FOR_STORY {
            let from_path = format!("{named}/{old_name}.xml");
            if let Some(loaded) = read_file(&context, &from_set, &from_path)? {
                moving.push(Moving {
                    from_path,
                    to_path: format!("{named}/{new_name}.xml"),
                    loaded,
                });
            }
        }
    }
    // and the layout sketches of an outline, which are found beside it by its name
    if kind.kind == "outline" {
        for sketch in super::hemp_files(&from_set) {
            let name = sketch.strip_prefix("outline/").unwrap_or_default();
            if !beside(&old_name, name, &["excalidraw"]) {
                continue;
            }
            if let Some(loaded) = read_file(&context, &from_set, &sketch)? {
                moving.push(Moving {
                    to_path: format!(
                        "outline/{new_name}{}",
                        name.strip_prefix(old_name.as_str()).unwrap_or(name)
                    ),
                    from_path: sketch,
                    loaded,
                });
            }
        }
    }
    // the images beside the file move once it has: none may take the place of another
    let images = kept.map_or_else(Vec::new, |kept| {
        moves(&from_set.hemp_dir().join(kept.dir), &old_name, &new_name)
    });
    for (_, image) in &images {
        if to_set.hemp_dir().join(dir).join(image).exists() {
            return Err(LibError::new(format!(
                "{}:{dir}/{image} is there already",
                to_set.component
            )));
        }
    }
    let reference = |component: &str, path: &str| Reference {
        component: Some(component.to_string()),
        path: super::file_ref(path).trim_end_matches(".excalidraw").to_string(),
        id: None,
    };
    let mut remap = Remap::default();
    let mut ids = Vec::new();
    for file in &moving {
        if read_file(&context, &to_set, &file.to_path)?.is_some() {
            return Err(LibError::new(format!(
                "{}:{} is there already",
                to_set.component,
                super::file_ref(&file.to_path)
            )));
        }
        let from = reference(&from_set.component, &file.from_path);
        if file.from_path.ends_with(".xml") {
            ids.extend(index_ids(&outline_of(&file.loaded.text)?, &from));
        } else {
            ids.push(from.index_id("board", &from_set.component));
        }
        remap.add(from, reference(&to_set.component, &file.to_path));
    }
    let mut changes = Vec::new();
    let mut actors = BTreeSet::new();
    for file in &moving {
        let from = reference(&from_set.component, &file.from_path);
        let to = reference(&to_set.component, &file.to_path);
        let text = if file.from_path.ends_with(".xml") {
            let (moved, named) = moved_text(&file.loaded.text, &from, &to)?;
            actors.extend(named);
            // what it names among the files moving (an analysis's story) follows them
            rewrite_xml(&moved, &to_set.component, &remap)?.unwrap_or(moved)
        } else {
            super::links::rewrite_tokens(&file.loaded.text, &remap).unwrap_or_else(|| file.loaded.text.clone())
        };
        changes.push(FileChange::create(
            &to_set.root_id,
            &to_set.relative(&file.to_path),
            text,
        ));
        changes.push(FileChange::remove(
            &from_set.root_id,
            &from_set.relative(&file.from_path),
            &file.loaded.hash,
            Some(to_set.relative(&file.to_path)),
        ));
    }
    if from_set.component != to_set.component {
        if let Some(change) = super::items::added_actors(&context, &from_set, &to_set, &actors)? {
            changes.push(change);
        }
    }
    let mut out = changes::commit_moved(&context, &from_set, changes, &remap, &ids)?;
    let left = move_beside(&context, &from_set, &to_set, dir, &images);
    if !left.is_empty() {
        let mut skipped = super::list(&out, "skipped");
        skipped.extend(left);
        out.insert("skipped".into(), json_value(&skipped));
    }
    out.insert(
        "reference".into(),
        Value::string(reference(&to_set.component, &moving[0].to_path).to_string()),
    );
    out.insert("rootPath".into(), Value::string(to_set.relative(&moving[0].to_path)));
    Ok(out)
}

/// `text`, an `actors.xml`, with the actor `id` renamed to `name`, its earlier id recorded in `was` when the id changes.
pub(crate) fn rename_actor_text(text: &str, id: &str, name: &str) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = super::items::actor_node(&outline, id)?;
    let new_id = hemp::actor_id(name);
    if new_id.is_empty() {
        return Err(LibError::new("an actor has a name"));
    }
    if new_id != id && super::items::actor_node(&outline, &new_id).is_ok() {
        return Err(LibError::new(format!("an actor {new_id} is there already")));
    }
    let at = Locator::Path(node.path.clone());
    let mut ops = vec![Op::SetAttribute {
        at: at.clone(),
        name: "name".into(),
        value: name.trim().to_string(),
    }];
    if new_id != id {
        let mut was: Vec<&str> = node.attr("was").unwrap_or_default().split_whitespace().collect();
        was.push(id);
        ops.push(Op::SetAttribute {
            at,
            name: "was".into(),
            value: was.join(" "),
        });
    }
    apply(text, &ops)
}

/// `rename#HempActor`: an actor's name changed (`name`); when its id changes (§3.2: the name without spaces), every
/// `actors` attribute and every link and tag that names it is rewritten in one change set, its earlier id recorded,
/// and its experience story renamed with it.
fn rename_actor(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let set = set_of(&context, parameters)?;
    let id = text(parameters, "actorId");
    let name = text(parameters, "name");
    let actors = super::require_file(&context, &set, "actors.xml")?;
    super::check_hash(parameters, "hash", &actors, &format!("{}:actors", set.component))?;
    let new = rename_actor_text(&actors.text, &id, &name)?;
    let new_id = hemp::actor_id(&name);
    let mut changes = vec![FileChange::update(
        &set.root_id,
        &set.relative("actors.xml"),
        &actors.hash,
        new,
    )];
    let mut remap = Remap::default();
    let actor = |id: &str| Reference {
        component: Some(set.component.clone()),
        path: "actors".into(),
        id: Some(id.to_string()),
    };
    remap.add(actor(&id), actor(&new_id));
    let experience = |id: &str| Reference {
        component: Some(set.component.clone()),
        path: format!("experience/{id}"),
        id: None,
    };
    let mut ids = vec![actor(&id).index_id("actor", &set.component)];
    if new_id != id {
        let from_path = format!("experience/{id}.xml");
        if let Some(loaded) = read_file(&context, &set, &from_path)? {
            let to_path = format!("experience/{new_id}.xml");
            if read_file(&context, &set, &to_path)?.is_some() {
                return Err(LibError::new(format!(
                    "{}:experience/{new_id} is there already",
                    set.component
                )));
            }
            remap.add(experience(&id), experience(&new_id));
            ids.extend(index_ids(&outline_of(&loaded.text)?, &experience(&id)));
            let (moved, _) = moved_text(&loaded.text, &experience(&id), &experience(&new_id))?;
            let moved = rewrite_xml(&moved, &set.component, &remap)?.unwrap_or(moved);
            changes.push(FileChange::create(&set.root_id, &set.relative(&to_path), moved));
            changes.push(FileChange::remove(
                &set.root_id,
                &set.relative(&from_path),
                &loaded.hash,
                Some(set.relative(&to_path)),
            ));
        }
    }
    // the remap has nothing when the id stays
    let mut out = changes::commit_moved(&context, &set, changes, &remap, &ids)?;
    out.insert("actorId".into(), Value::string(new_id));
    Ok(out)
}

#[cfg(test)]
#[path = "rename_tests.rs"]
mod tests;
