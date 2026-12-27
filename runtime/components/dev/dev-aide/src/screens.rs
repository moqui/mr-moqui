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

//! `org.moqui.devaide.ScreenServices`: the screen builder's server side (plans/archive/design-dev-aide.md 11). The screen tree
//! as the screen facade mounts it, one level at a time; the screen view of a file or an app page (the base screen, where
//! it renders, the site's `screen-extend` of it for an upstream screen, D17); the canvas buffers, the unsaved texts of a
//! Design frame, which the screen overlay's provider answers for `buffer:<id>` tokens (F14) so the frame renders the
//! buffer and not the file; the stamps of a stamped render resolved to their files (F10); and a new subscreen from an
//! archetype of the style guide's gallery.

// hemp: dev-aide:outline/ScreenTree
use std::path::Path;

use moqui_core::context::{Error, ExecutionContext, ExecutionContextFactory};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use crate::confine::Resolved;
use crate::roots::{self, Root, RootKind};
use crate::site;
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_screen_children), get_screen_children)?;
    registry.service_function(moqui_core::service_location!(get_screen_view), get_screen_view)?;
    registry.service_function(moqui_core::service_location!(put_canvas_buffer), put_canvas_buffer)?;
    registry.service_function(moqui_core::service_location!(resolve_stamps), resolve_stamps)?;
    registry.service_function(moqui_core::service_location!(create_subscreen), create_subscreen)?;
    registry.service_function(moqui_core::service_location!(update_subscreen), update_subscreen)?;
    registry.service_function(moqui_core::service_location!(remove_screen), remove_screen)?;
    registry.service_function(moqui_core::service_location!(move_screen), move_screen)
}

use moqui_lib::xml_edit::{Locator, Op, OutlineNode, Position};

/// Apply `build`'s operations (from the file's outline) to a file and save it through the save pipeline; a file not
/// there starts as `missing`.
fn edit_file(
    context: &Context,
    root: &Root,
    relative: &str,
    missing: &str,
    build: impl FnOnce(&OutlineNode) -> Result<Vec<Op>, LibError>,
) -> Result<Parameters, LibError> {
    let resolved = context.resolve(root, relative)?;
    let (text, base) = match std::fs::read(&resolved.path) {
        Ok(bytes) => (
            String::from_utf8_lossy(&bytes).into_owned(),
            crate::workspace::sha256(&bytes),
        ),
        Err(_) => (missing.to_string(), String::new()),
    };
    let outline = moqui_lib::xml_edit::outline(&text)?;
    let ops = build(&outline)?;
    if ops.is_empty() {
        return Ok(Parameters::new());
    }
    let applied = moqui_lib::xml_edit::apply(&text, &ops)?;
    crate::workspace::save_text(context, root, &resolved, &applied.text, &base, None)
}

fn child<'a>(node: &'a OutlineNode, name: &str) -> Option<&'a OutlineNode> {
    node.children.iter().find(|child| child.name == name)
}

/// `update#Subscreen`: a subscreen made the default of its parent, or given a menu index (11.1): in the parent's file
/// (`subscreens default-item`, a `subscreens-item`'s `menu-index`, or a directory screen's own `default-menu-index`),
/// or for an upstream parent in the site's `screen-extend` of it (its `subscreens` merge, D17).
fn update_subscreen(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let root = context.root(&text(parameters, "parentRootId"))?;
    let parent = text(parameters, "parentPath");
    let name = text(parameters, "name");
    let make_default = text(parameters, "isDefault") == "true";
    let menu_index = text(parameters, "menuIndex");
    // both go into the parent's XML as attribute values
    if !valid_screen_name(&name) {
        return Err(LibError::new("a screen name is letters, digits and _"));
    }
    if !menu_index.chars().all(|ch| ch.is_ascii_digit()) {
        return Err(LibError::new("a menu index is a whole number"));
    }
    let mounted = text(parameters, "mountedBy");
    if name.is_empty() {
        return Err(LibError::new("name the subscreen"));
    }
    if context.may_write(root, &parent).is_ok() {
        // a directory screen keeps its menu index in its own file
        if !menu_index.is_empty() && mounted == "directory" {
            let own = format!("{}/{name}.xml", parent.trim_end_matches(".xml"));
            edit_file(&context, root, &own, "", |_| {
                Ok(vec![Op::SetAttribute {
                    at: Locator::Path(Vec::new()),
                    name: "default-menu-index".into(),
                    value: menu_index.clone(),
                }])
            })?;
        }
        return edit_file(&context, root, &parent, "", |outline| {
            let mut ops = Vec::new();
            let subscreens = child(outline, "subscreens");
            if make_default {
                match subscreens {
                    Some(node) => ops.push(Op::SetAttribute {
                        at: Locator::Path(node.path.clone()),
                        name: "default-item".into(),
                        value: name.clone(),
                    }),
                    // where the schema has it: before the actions and widgets
                    None => ops.push(
                        match outline.children.iter().find(|child| {
                            ["always-actions", "pre-actions", "actions", "widgets"].contains(&child.name.as_str())
                        }) {
                            Some(next) => Op::Insert {
                                at: Locator::Path(next.path.clone()),
                                position: Position::Before,
                                xml: format!("<subscreens default-item=\"{name}\"/>"),
                            },
                            None => Op::Insert {
                                at: Locator::Path(Vec::new()),
                                position: Position::Last,
                                xml: format!("<subscreens default-item=\"{name}\"/>"),
                            },
                        },
                    ),
                }
            }
            if !menu_index.is_empty() && mounted != "directory" {
                if let Some(item) = subscreens.and_then(|node| {
                    node.children
                        .iter()
                        .find(|item| item.name == "subscreens-item" && item.attr("name") == Some(name.as_str()))
                }) {
                    ops.push(Op::SetAttribute {
                        at: Locator::Path(item.path.clone()),
                        name: "menu-index".into(),
                        value: menu_index.clone(),
                    });
                }
            }
            Ok(ops)
        });
    }
    // an upstream parent: its subscreens merge in the site's screen-extend of it
    let attributes: Vec<(&str, String)> = if menu_index.is_empty() {
        Vec::new()
    } else {
        vec![("menu-index", menu_index.clone())]
    };
    extend_subscreens(
        &context,
        root,
        &parent,
        &name,
        make_default,
        &attributes,
        !menu_index.is_empty(),
    )
}

/// A `screen-extend` with nothing in it yet.
const EMPTY_EXTEND: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<screen-extend xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:noNamespaceSchemaLocation=\"http://moqui.org/xsd/mr-xml-screen.xsd\">\n</screen-extend>\n";

/// The site's `screen-extend` of an upstream `parent` (its `subscreens` merge, D17): `default-item` set to `name` when
/// `make_default`, and the `subscreens-item` of `name` given `attributes`, or added with them when `add`.
fn extend_subscreens(
    context: &Context,
    root: &Root,
    parent: &str,
    name: &str,
    make_default: bool,
    attributes: &[(&str, String)],
    add: bool,
) -> Result<Parameters, LibError> {
    let location = location_of(root, parent).ok_or_else(|| LibError::new(format!("{parent} is in no component")))?;
    let target = site::extension_of(context, &location)
        .ok_or_else(|| LibError::new("the parent is upstream and there is no site component to extend it in"))?;
    let site_root = context.root(&target.root_id)?.clone();
    edit_file(context, &site_root, &target.path, EMPTY_EXTEND, |outline| {
        subscreens_ops(outline, name, make_default, attributes, add)
    })
}

/// The text of a component's `screen-extend` of a screen, `text` (one made new for `None`), with the subscreen `name` at
/// `location` mounted by it, titled `menu_title`: Create screen's, for a parent in another component.
///
/// # Errors
///
/// Returns an error when `text` is no XML, and when it mounts another screen as `name`.
pub(crate) fn mounted_text(
    text: Option<&str>,
    name: &str,
    location: &str,
    menu_title: &str,
) -> Result<String, LibError> {
    let text = text.unwrap_or(EMPTY_EXTEND);
    let attributes = [
        ("location", location.to_string()),
        ("menu-title", menu_title.to_string()),
    ];
    let ops = subscreens_ops(&moqui_lib::xml_edit::outline(text)?, name, false, &attributes, true)?;
    Ok(moqui_lib::xml_edit::apply(text, &ops)?.text)
}

/// Refuse to mount the screen at `location` as the subscreen `name` of another component's screen, the one at `parent`,
/// while that has a subscreen of the name at another location: a file in its directory, an item of its own or of any
/// component's `screen-extend`, the conf's, or a row's. The new one would take its place in the application.
///
/// # Errors
///
/// Returns an error when the name is taken, saying by what, and when the parent does not load.
pub(crate) fn check_name_free(context: &Context, parent: &str, name: &str, location: &str) -> Result<(), LibError> {
    let definition = moqui_core::screen::ScreenFacade::of(&context.factory).screen_def(&context.factory, parent)?;
    match definition.subscreens.get(name) {
        Some(there) => same_location(parent, name, &there.location, location),
        None => Ok(()),
    }
}

/// [`check_name_free`] for a parent in the component the new screen is made in, whose `file` is given: that component may
/// be one that is not loaded, or a worktree's copy of one that is, and then the items are those written in the file.
///
/// # Errors
///
/// Returns an error when the name is taken, saying by what.
pub(crate) fn check_own_name_free(
    context: &Context,
    file: &Path,
    parent: &str,
    name: &str,
    location: &str,
) -> Result<(), LibError> {
    let is_loaded = context.factory.components().iter().any(|component| {
        parent
            .strip_prefix(&format!("component://{}/", component.name))
            .and_then(|rest| std::fs::canonicalize(component.location.join(rest)).ok())
            .is_some_and(|loaded| std::fs::canonicalize(file).is_ok_and(|file| file == loaded))
    });
    let facade = moqui_core::screen::ScreenFacade::of(&context.factory);
    let definition = is_loaded
        .then(|| facade.screen_def(&context.factory, parent).ok())
        .flatten();
    let there = match definition {
        Some(definition) => definition.subscreens.get(name).map(|item| item.location.clone()),
        // a parent that does not load or parse yet still gets its subscreens
        None => std::fs::read_to_string(file)
            .ok()
            .and_then(|text| moqui_lib::xml_edit::outline(&text).ok())
            .and_then(|outline| written_location(&outline, name)),
    };
    there.map_or(Ok(()), |there| same_location(parent, name, &there, location))
}

/// The location that a screen's own `subscreens-item` of `name` gives; None for one without, which is the file of its
/// name in the screen's directory.
fn written_location(outline: &OutlineNode, name: &str) -> Option<String> {
    child(outline, "subscreens")?
        .children
        .iter()
        .find(|item| item.name == "subscreens-item" && item.attr("name") == Some(name))?
        .attr("location")
        .filter(|location| !location.is_empty())
        .map(str::to_string)
}

/// Refuse another `location` for the subscreen `name` of `parent`, which is mounted from `there`.
fn same_location(parent: &str, name: &str, there: &str, location: &str) -> Result<(), LibError> {
    if there == location {
        return Ok(());
    }
    Err(LibError::new(format!(
        "{parent} has a subscreen {name} already, {there}: give the new screen another name"
    )))
}

/// The operations of [`extend_subscreens`] on the outline of a `screen-extend`. An item that is there keeps its
/// location: another one is refused.
fn subscreens_ops(
    outline: &OutlineNode,
    name: &str,
    make_default: bool,
    attributes: &[(&str, String)],
    add: bool,
) -> Result<Vec<Op>, LibError> {
    let item = format!(
        "<subscreens-item name=\"{name}\"{}/>",
        attributes
            .iter()
            .map(|(attribute, value)| format!(" {attribute}=\"{}\"", crate::workspace::xml_attr(value)))
            .collect::<String>()
    );
    let mut ops = Vec::new();
    match child(outline, "subscreens") {
        Some(node) => {
            if make_default {
                ops.push(Op::SetAttribute {
                    at: Locator::Path(node.path.clone()),
                    name: "default-item".into(),
                    value: name.to_string(),
                });
            }
            match node
                .children
                .iter()
                .find(|have| have.name == "subscreens-item" && have.attr("name") == Some(name))
            {
                Some(have) => {
                    let new = attributes.iter().find(|(attribute, _)| *attribute == "location");
                    if let Some((_, new)) = new {
                        // one without a location mounts the file of its name in the screen's own directory
                        let there = have.attr("location").filter(|text| !text.is_empty());
                        let there = there.unwrap_or("a file in the screen's directory");
                        same_location("the screen-extend", name, there, new)?;
                    }
                    ops.extend(attributes.iter().map(|(attribute, value)| Op::SetAttribute {
                        at: Locator::Path(have.path.clone()),
                        name: (*attribute).to_string(),
                        value: value.clone(),
                    }));
                }
                None if add => ops.push(Op::Insert {
                    at: Locator::Path(node.path.clone()),
                    position: Position::Last,
                    xml: item,
                }),
                None => {}
            }
        }
        None if make_default || add => ops.push(Op::Insert {
            at: Locator::Path(Vec::new()),
            position: Position::Last,
            xml: format!(
                "<subscreens{}>{}</subscreens>",
                if make_default {
                    format!(" default-item=\"{name}\"")
                } else {
                    String::new()
                },
                if add { item.as_str() } else { "" }
            ),
        }),
        None => {}
    }
    Ok(ops)
}

/// What references a screen, from the index: each with its file and line.
fn screen_refs(context: &Context, location: &str) -> Result<Vec<Json>, LibError> {
    Ok(moqui_devkit::index::refs(
        &context.factory,
        &format!("screen:{location}"),
        moqui_devkit::index::Direction::In,
        &[],
    )?
    .iter()
    .filter(|entry| entry.ref_type != "extend" && entry.ref_type != "anchor")
    .map(|entry| {
        let mut out = site::located(context, &entry.path);
        out["line"] = json!(entry.line);
        out["refType"] = json!(entry.ref_type);
        out
    })
    .collect())
}

/// A screen's file and the directory of its subscreens, which may not be there: each a path the user may write, checked by
/// itself.
struct ScreenFiles {
    file: Resolved,
    directory: Resolved,
}

impl ScreenFiles {
    /// Those of the screen at `path`, to be moved or removed, or made by a move. It asks before one of them that is conf
    /// ([`Context::confirm_conf`]), as nothing says yet that the file is a screen.
    fn of(context: &Context, root: &Root, path: &str) -> Result<Self, LibError> {
        let file = context.resolve(root, path)?;
        let Some(directory) = file.relative.strip_suffix(".xml").filter(|name| !name.ends_with('/')) else {
            return Err(LibError::new(format!(
                "{} is no screen: its name ends in .xml",
                file.relative
            )));
        };
        let directory = context.resolve(root, directory)?;
        context.may_write(root, &file.relative)?;
        context.may_take(root, &directory)?;
        context.confirm_conf(root, &file)?;
        context.confirm_conf(root, &directory)?;
        Ok(Self { file, directory })
    }

    /// The files of the two paths that no commit has as they are: changed, never added, or ignored, and every one of a root
    /// that git does not keep. A link counts as the one file it is.
    fn in_no_commit(&self, context: &Context, root: &Root) -> Result<Vec<String>, LibError> {
        let own = |resolved: &Resolved| {
            let entry = resolved.entry.strip_prefix(&root.path);
            entry.map_or_else(
                |_| resolved.relative.clone(),
                |own| own.to_string_lossy().replace('\\', "/"),
            )
        };
        if root.kind == RootKind::Git {
            let (file, directory) = (own(&self.file), own(&self.directory));
            let args = ["--untracked-files=all", "--ignored=matching", "--", &file, &directory];
            let status = context.git().status(&root.path, &args)?;
            return Ok(status.entries.into_iter().map(|entry| entry.path).collect());
        }
        let mut found = Vec::new();
        let mut left = vec![self.file.entry.clone(), self.directory.entry.clone()];
        while let Some(path) = left.pop() {
            match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_dir() => {
                    let entries = std::fs::read_dir(&path).and_then(Iterator::collect::<Result<Vec<_>, _>>);
                    let entries =
                        entries.map_err(|err| LibError::new(format!("{}: {err}", self.directory.relative)))?;
                    left.extend(entries.iter().map(std::fs::DirEntry::path));
                }
                Ok(_) => found.push(
                    path.strip_prefix(&root.path)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .replace('\\', "/"),
                ),
                Err(_) => {}
            }
        }
        found.sort();
        Ok(found)
    }

    /// The directory of the subscreens, where there is one.
    fn subscreens(&self) -> Option<&Resolved> {
        Some(&self.directory).filter(|directory| directory.path.is_dir())
    }

    /// That the file is a screen's.
    fn is_screen(&self) -> Result<(), LibError> {
        let named = &self.file.relative;
        let text = std::fs::read_to_string(&self.file.path).map_err(|err| LibError::new(format!("{named}: {err}")))?;
        let screen = moqui_lib::node::MNode::parse_root_only(named, &text)
            .is_ok_and(|root| root.has_name("screen") || root.has_name("screen-extend"));
        if screen {
            Ok(())
        } else {
            Err(LibError::new(format!(
                "{named} is no screen: move or delete it in Files"
            )))
        }
    }
}

/// `remove#Screen`: a screen's file and its directory of subscreens, which the answer and the audit row name; with what
/// references it answered first, and removed when `confirm` (11.1).
fn remove_screen(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let root = context.root(&text(parameters, "rootId"))?;
    let files = ScreenFiles::of(&context, root, &text(parameters, "path"))?;
    files.is_screen()?;
    let (resolved, subscreens) = (&files.file, files.subscreens());
    let location = location_of(root, &resolved.relative).unwrap_or_default();
    let refs = screen_refs(&context, &location)?;
    let mut out = Parameters::new();
    out.insert("refs".into(), json_value(&refs));
    if text(parameters, "confirm") != "true" {
        let some = |named: &mut dyn Iterator<Item = String>, count: usize| {
            let named: Vec<String> = named.take(5).collect();
            format!("{count} ({}{})", named.join(", "), if count > 5 { ", …" } else { "" })
        };
        let mut why = Vec::new();
        if !refs.is_empty() {
            let mut named = refs
                .iter()
                .map(|entry| format!("{}:{}", entry["path"].as_str().unwrap_or_default(), entry["line"]));
            why.push(format!("is used by {}", some(&mut named, refs.len())));
        }
        let lost = files.in_no_commit(&context, root)?;
        if !lost.is_empty() {
            let count = lost.len();
            why.push(format!(
                "would go for good with files that no commit has as they are: {}",
                some(&mut lost.into_iter(), count)
            ));
        }
        if !why.is_empty() {
            let with = subscreens.map_or(String::new(), |directory| format!(" (with {}/)", directory.relative));
            return Err(LibError::new(format!(
                "{}{with} {}: confirm to remove it anyway",
                resolved.relative,
                why.join(", and ")
            )));
        }
    }
    let before = std::fs::read(&resolved.path)
        .ok()
        .map(|bytes| crate::workspace::sha256(&bytes));
    crate::workspace::unfenced(moqui_core::entity::fence::Effect::Resource, &resolved.relative)?;
    crate::workspace::delete_entry(resolved).map_err(|err| LibError::new(format!("{}: {err}", resolved.relative)))?;
    let left = subscreens.and_then(|directory| {
        let gone = crate::workspace::delete_entry(directory);
        gone.err()
            .map(|err| format!("{}/ was not removed: {err}", directory.relative))
    });
    crate::audit::record(
        &context.facade,
        &crate::audit::Write {
            action: "DAA_DELETE",
            root: &root.id,
            path: &resolved.relative,
            hash_before: before.as_deref(),
            detail: subscreens.map(|directory| json!({ "directory": directory.relative, "left": left })),
            ..Default::default()
        },
    );
    let report = moqui_devkit::reload_paths(
        &context.factory,
        &[resolved.entry.clone(), files.directory.entry.clone()],
    );
    if let Some(why) = left {
        return Err(LibError::new(format!("{} was removed, and {why}", resolved.relative)));
    }
    out.insert("removed".into(), Value::Bool(true));
    if let Some(directory) = subscreens {
        out.insert("directory".into(), Value::string(&directory.relative));
    }
    out.insert("reload".into(), json_value(&report));
    Ok(out)
}

/// `move#Screen`: a screen's file and its directory of subscreens moved to `to` (a path in the same root); with
/// `updateRefs`, each file that names the old location (the index's references) is saved naming the new one, those the
/// user may not write left and listed (11.1). Audited.
fn move_screen(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let root = context.root(&text(parameters, "rootId"))?;
    let from_files = ScreenFiles::of(&context, root, &text(parameters, "path"))?;
    let to_files = ScreenFiles::of(&context, root, &text(parameters, "to"))?;
    from_files.is_screen()?;
    let (from, to) = (&from_files.file, &to_files.file);
    if to.path.exists() {
        return Err(LibError::new(format!("{} is there already", to.relative)));
    }
    let subscreens = from_files.subscreens();
    if subscreens.is_some() && to_files.directory.path.exists() {
        return Err(LibError::new(format!(
            "{} is there already",
            to_files.directory.relative
        )));
    }
    let old_location = location_of(root, &from.relative).unwrap_or_default();
    let new_location = location_of(root, &to.relative).unwrap_or_default();
    let refs = screen_refs(&context, &old_location)?;
    // a mount in a conf is asked about before anything moves
    if text(parameters, "updateRefs") == "true" {
        for entry in &refs {
            let (Some(root_id), Some(path)) = (entry["rootId"].as_str(), entry["path"].as_str()) else {
                continue;
            };
            let Ok(ref_root) = context.root(root_id) else {
                continue;
            };
            if let Ok(resolved) = context.resolve(ref_root, path) {
                context.confirm_conf(ref_root, &resolved)?;
            }
        }
    }
    crate::workspace::unfenced(moqui_core::entity::fence::Effect::Resource, &to.relative)?;
    if let Some(parent) = to.path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| LibError::new(err.to_string()))?;
    }
    std::fs::rename(&from.entry, &to.entry).map_err(|err| LibError::new(format!("{}: {err}", from.relative)))?;
    let (old_dir, new_dir) = (from_files.directory.entry.clone(), to_files.directory.entry.clone());
    if let Some(directory) = subscreens {
        if let Err(err) = std::fs::rename(&old_dir, &new_dir) {
            // the screen stays with its subscreens
            let back = match std::fs::rename(&to.entry, &from.entry) {
                Ok(()) => String::new(),
                Err(back) => format!(" ({} is there now: {back})", to.relative),
            };
            return Err(LibError::new(format!("{}: {err}{back}", directory.relative)));
        }
    }
    crate::audit::record(
        &context.facade,
        &crate::audit::Write {
            action: "DAA_MOVE",
            root: &root.id,
            path: &from.relative,
            detail: Some(json!({ "to": to.relative, "directory": subscreens.map(|directory| &directory.relative) })),
            ..Default::default()
        },
    );
    let mut updated = Vec::new();
    let mut skipped = Vec::new();
    if text(parameters, "updateRefs") == "true" && !old_location.is_empty() {
        let mut files: Vec<(String, String)> = refs
            .iter()
            .filter_map(|entry| {
                Some((
                    entry["rootId"].as_str()?.to_string(),
                    entry["path"].as_str()?.to_string(),
                ))
            })
            .collect();
        files.sort();
        files.dedup();
        for (root_id, path) in files {
            let Ok(ref_root) = context.root(&root_id).cloned() else {
                continue;
            };
            let Ok(resolved) = context.resolve(&ref_root, &path) else {
                continue;
            };
            let Ok(bytes) = std::fs::read(&resolved.path) else {
                continue;
            };
            let before = String::from_utf8_lossy(&bytes).into_owned();
            let after = before.replace(&old_location, &new_location);
            if after == before {
                continue;
            }
            match crate::workspace::save_text(
                &context,
                &ref_root,
                &resolved,
                &after,
                &crate::workspace::sha256(&bytes),
                None,
            ) {
                Ok(_) => updated.push(format!("{root_id}:{path}")),
                Err(err) => skipped.push(format!("{root_id}:{path}: {err}")),
            }
        }
    }
    let report = moqui_devkit::reload_paths(
        &context.factory,
        &[from.entry.clone(), to.entry.clone(), old_dir, new_dir],
    );
    let mut out = Parameters::new();
    if subscreens.is_some() {
        out.insert("directory".into(), Value::string(&to_files.directory.relative));
    }
    out.insert("refs".into(), json_value(&refs));
    out.insert("updated".into(), json_value(&updated));
    out.insert("skipped".into(), json_value(&skipped));
    out.insert("reload".into(), json_value(&report));
    Ok(out)
}

/// The root the tree starts at: the apps under the shell.
const APPS: &str = "component://webroot/screen/webroot/apps.xml";
/// The shell's path of `APPS`.
const APPS_PATH: &str = "/qapps";

/// `component://<component>/<path>` of a file of a root.
pub(crate) fn location_of(root: &Root, relative: &str) -> Option<String> {
    let component = root.component_of(relative)?;
    let rest = if component.path.is_empty() {
        relative.to_string()
    } else {
        relative.strip_prefix(&format!("{}/", component.path))?.to_string()
    };
    Some(format!("component://{}/{rest}", component.name))
}

/// A file as the Workspace opens it: its root, its path in the root, and whether it is the site's.
struct RootFile {
    root_id: String,
    relative: String,
    site: bool,
}

/// The file of a `component://` location, or a path, as the Workspace opens it.
fn file_of(context: &Context, location: &str) -> Option<RootFile> {
    let path = match location.strip_prefix("component://") {
        Some(rest) => {
            let (name, rest) = rest.split_once('/')?;
            context
                .factory
                .components()
                .iter()
                .find(|component| component.name == name)
                .map(|component| component.location.join(rest))?
        }
        None => Path::new(location).to_path_buf(),
    };
    let path = std::fs::canonicalize(&path).unwrap_or(path);
    let (root, relative) = roots::locate(&context.roots, &path)?;
    Some(RootFile {
        root_id: root.id.clone(),
        // edited in place: a site component's, or a root developed here
        site: root.is_own_path(&relative),
        relative,
    })
}

/// `get#ScreenChildren`: the subscreens of a screen (the apps under the shell when none is named), each with its URL
/// path under `path`, its file, and how it is mounted.
fn get_screen_children(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let location = Some(text(parameters, "location"))
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| APPS.into());
    let path = Some(text(parameters, "path"))
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| APPS_PATH.into());
    let children: Vec<Json> = moqui_core::screen::info::screen_children(&context.factory, &location)?
        .into_iter()
        .map(|row| {
            let mut out = moqui_lib::json::to_json(&Value::Map(row));
            let name = out["name"].as_str().unwrap_or_default().to_string();
            out["path"] = json!(format!("{path}/{name}"));
            if let Some(file) = out["location"]
                .as_str()
                .and_then(|location| file_of(&context, location))
            {
                out["rootId"] = json!(file.root_id);
                out["relativePath"] = json!(file.relative);
                out["site"] = json!(file.site);
            }
            out
        })
        .collect();
    let mut out = Parameters::new();
    out.insert("children".into(), json_value(&children));
    Ok(out)
}

/// The URL path under the shell where the screen at `location` renders: a walk of the tree from the apps, at most a
/// few hundred screens deep enough for an app's pages.
pub(crate) fn path_of(factory: &ExecutionContextFactory, location: &str) -> Option<String> {
    let mut queue = std::collections::VecDeque::from([(APPS.to_string(), APPS_PATH.to_string(), 0usize)]);
    let mut seen = 0usize;
    while let Some((at, path, depth)) = queue.pop_front() {
        seen += 1;
        if seen > 600 || depth > 6 {
            break;
        }
        for row in moqui_core::screen::info::screen_children(factory, &at).unwrap_or_default() {
            let child = moqui_lib::object::to_plain_string(row.get("location").unwrap_or(&Value::Null));
            let name = moqui_lib::object::to_plain_string(row.get("name").unwrap_or(&Value::Null));
            let child_path = format!("{path}/{name}");
            if child == location {
                return Some(child_path);
            }
            if row.get("error").is_none() {
                queue.push_back((child, child_path, depth + 1));
            }
        }
    }
    None
}

/// The location of the screen that the file at `location` is shown as: its own, and for a `screen-extend` that of the
/// screen it extends.
///
/// # Errors
///
/// Returns an error when a `screen-extend` extends no screen, and when its short path fits those of several components,
/// naming them.
pub(crate) fn shown_screen(factory: &ExecutionContextFactory, location: &str) -> Result<String, LibError> {
    if !location.contains("/screen-extend/") {
        return Ok(location.to_string());
    }
    match moqui_core::screen::extended_screens(&factory.components(), location).as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(LibError::new(format!(
            "{location} extends no screen: none is at its path, or a screen-extend at the screen's full path is read in \
             its place"
        ))),
        several => Err(LibError::new(format!(
            "{location} extends more than one screen, {}: open the one you mean",
            several.join(", ")
        ))),
    }
}

/// `get#ScreenView`: a screen as the builder opens it, from its file (`rootId` and `path`, a screen or a
/// `screen-extend`) or an app page (`page`, its path and query): the base screen's location and file, where it renders
/// and with what parameters, whether it is upstream, and where its edits go (the base file in place, or the site's
/// `screen-extend` of it).
fn get_screen_view(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let page = text(parameters, "page");
    let (mut url_path, query) = match page.split_once('?') {
        Some((path, query)) => (path.to_string(), query.to_string()),
        None => (page.clone(), String::new()),
    };
    let location = if !url_path.is_empty() {
        // the shell's pages (/qapps/..., /apps/...) are the apps' screens; anything else is under the webroot
        let under_apps = ["/qapps/", "/apps/"]
            .iter()
            .find_map(|prefix| url_path.strip_prefix(prefix));
        let parsed = match under_apps {
            Some(rest) => moqui_core::screen::ScreenUrlInfo::parse(&context.factory, APPS, &format!("/{rest}"), 0)?,
            None => moqui_core::screen::ScreenUrlInfo::parse(
                &context.factory,
                moqui_core::screen::ROOT_SCREEN,
                &url_path,
                0,
            )?,
        };
        if under_apps.is_some() && url_path.starts_with("/apps/") {
            url_path = url_path.replacen("/apps/", "/qapps/", 1);
        }
        parsed.target_screen.location.clone()
    } else {
        let root = context.root(&text(parameters, "rootId"))?;
        let relative = text(parameters, "path");
        let location =
            location_of(root, &relative).ok_or_else(|| LibError::new(format!("{relative} is in no component")))?;
        shown_screen(&context.factory, &location)?
    };
    if url_path.is_empty() {
        url_path = path_of(&context.factory, &location).unwrap_or_default();
    }
    let base = file_of(&context, &location);
    let base_site = base.as_ref().is_some_and(|file| file.site);
    let in_place = base_site || context.upstream_edits();
    let extension = (!in_place).then(|| site::extension_of(&context, &location)).flatten();
    let definition = moqui_core::screen::ScreenFacade::of(&context.factory).screen_def(&context.factory, &location)?;
    let parameters_list: Vec<Json> = definition
        .parameters
        .iter()
        .map(|parameter| json!({ "name": parameter.name, "required": parameter.required }))
        .collect();
    let view = json!({
        "location": location,
        "base": base.as_ref().map(|file| json!({ "rootId": file.root_id, "path": file.relative, "site": file.site })),
        "urlPath": url_path,
        "query": query,
        "parameters": parameters_list,
        "upstream": !base_site,
        "inPlace": in_place,
        "extension": extension.map(|file| file.json()),
        "site": context.settings.default_site(),
        "renderModes": definition.render_modes,
        "tier": context.tier.name(),
    });
    let mut out = Parameters::new();
    out.insert("view".into(), json_value(&view));
    Ok(out)
}

/// `put#CanvasBuffer`: the unsaved texts a Design frame renders (`files`, a list of `{rootId, path, text}`, the
/// user's own files to write), kept under `bufferId` for the frame's `buffer:<id>` token (`crate::buffers`).
fn put_canvas_buffer(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let user = moqui_core::user::current_user_id()?.unwrap_or_default();
    let id = crate::buffers::buffer_id(parameters)?;
    let mut files = Vec::new();
    for file in crate::buffers::json_list(parameters, "files").iter().take(20) {
        files.push(crate::buffers::canvas_file(
            &context,
            file["rootId"].as_str().unwrap_or_default(),
            file["path"].as_str().unwrap_or_default(),
            file["text"].as_str().unwrap_or_default(),
        )?);
    }
    let count = files.len();
    lock(crate::buffers::store()).replace((user, id), files, std::time::Instant::now());
    let mut out = Parameters::new();
    out.insert("files".into(), Value::I64(i64::try_from(count).unwrap_or(0)));
    Ok(out)
}

/// `resolve#Stamps`: the stamps of a stamped render (`file:line:column`, the file a `component://` location or a
/// path) as the Workspace opens them: each with its root, path, line and column, and whether it is the site's.
fn resolve_stamps(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let stamps: Vec<String> = match parameters.get("stamps") {
        Some(Value::List(items)) => items.iter().map(moqui_lib::object::to_plain_string).collect(),
        Some(Value::String(raw)) if raw.starts_with('[') => serde_json::from_str(raw).unwrap_or_default(),
        Some(value) => moqui_lib::object::to_plain_string(value)
            .split(',')
            .map(str::to_string)
            .collect(),
        None => Vec::new(),
    };
    let mut resolved = serde_json::Map::new();
    for stamp in stamps.iter().take(500) {
        let mut parts = stamp.rsplitn(3, ':');
        let (Some(column), Some(line), Some(file)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        // a field a DbForm adds or changes: the form and the user groups it is for
        if let Some(form_id) = file.strip_prefix("dbform:") {
            let groups: Vec<String> = context
                .facade
                .find("moqui.screen.form.DbFormUserGroup")
                .and_then(|find| find.eq("formId", Value::string(form_id)).disable_authz().list())
                .map(|rows| {
                    rows.values()
                        .iter()
                        .filter_map(|row| row.fields().get("userGroupId").map(moqui_lib::object::to_plain_string))
                        .collect()
                })
                .unwrap_or_default();
            resolved.insert(stamp.clone(), json!({ "dbform": form_id, "groups": groups }));
            continue;
        }
        let entry = match file_of(&context, file) {
            Some(found) => json!({ "rootId": found.root_id, "path": found.relative, "site": found.site,
                "line": line.parse::<u32>().unwrap_or(0), "column": column.parse::<u32>().unwrap_or(0) }),
            None => json!({ "file": file, "line": line.parse::<u32>().unwrap_or(0) }),
        };
        resolved.insert(stamp.clone(), entry);
    }
    let mut out = Parameters::new();
    out.insert("stamps".into(), json_value(&Json::Object(resolved)));
    Ok(out)
}

/// The archetypes a new screen starts from (the style guide's §3, as the example component's gallery shows them).
pub(crate) const ARCHETYPES: &[&str] = &[
    "Landing",
    "List",
    "Detail",
    "Record360",
    "Task",
    "Board",
    "Calendar",
    "Split",
    "Settings",
    "Wizard",
    "Dialog",
    "Report",
    "Editor",
    "Panel",
];

/// `create#Subscreen`: a new screen file in the directory of a parent screen (`rootId` and `parentPath`, the parent's
/// file; the new one at `<parent dir>/<Parent>/<name>.xml`), from an archetype of the gallery (its XML, with its menu
/// title) or empty. For an upstream parent the file goes in the site component instead (`screen/<the parent's path
/// under screen/>/<name>.xml`) and a `subscreens-item` with its location in the site's `screen-extend` of the parent
/// mounts it there. Refused where the parent has a subscreen of that name from another place ([`check_name_free`]).
/// Answers its root and path, and whether the parent is upstream.
fn create_subscreen(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let root = context.root(&text(parameters, "rootId"))?;
    let parent = text(parameters, "parentPath");
    let name = text(parameters, "name");
    if !valid_screen_name(&name) {
        return Err(LibError::new("a screen name is letters, digits and _"));
    }
    let archetype = text(parameters, "archetype");
    let title = Some(text(parameters, "menuTitle"))
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| name.clone());
    let directory = parent
        .strip_suffix(".xml")
        .ok_or_else(|| LibError::new("the parent is a screen file"))?;
    let upstream = !root.is_own_path(&parent);
    // an upstream parent's new screen is the site's, mounted by its screen-extend of the parent
    let site_target = if upstream {
        let location =
            location_of(root, &parent).ok_or_else(|| LibError::new(format!("{parent} is in no component")))?;
        let rest = location.strip_prefix("component://").unwrap_or(&location);
        let rest = rest.split_once('/').map_or(rest, |(_, rest)| rest);
        let under = rest.strip_prefix("screen/").unwrap_or(rest).trim_end_matches(".xml");
        Some(
            site::site_path(&context, &format!("screen/{under}/{name}.xml")).ok_or_else(|| {
                LibError::new("the parent is upstream and there is no site component to make the screen in")
            })?,
        )
    } else {
        None
    };
    let file_root = match &site_target {
        Some(target) => context.root(&target.root_id)?.clone(),
        None => root.clone(),
    };
    let relative = site_target
        .as_ref()
        .map_or_else(|| format!("{directory}/{name}.xml"), |target| target.path.clone());
    let resolved = context.resolve(&file_root, &relative)?;
    if resolved.path.exists() {
        return Err(LibError::new(format!("{relative} is there already")));
    }
    let body = archetype_text(&context, &archetype, &title)?;
    let mounted = if upstream {
        let in_component = |root: &Root, path: &str| {
            location_of(root, path).ok_or_else(|| LibError::new(format!("{path} is in no component")))
        };
        let location = in_component(&file_root, &relative)?;
        check_name_free(&context, &in_component(root, &parent)?, &name, &location)?;
        Some(location)
    } else {
        // a file of no component is under no screen that is mounted
        if let (Some(at), Some(location)) = (location_of(root, &parent), location_of(root, &relative)) {
            check_own_name_free(&context, &context.resolve(root, &parent)?.path, &at, &name, &location)?;
        }
        None
    };
    let saved = crate::workspace::save_text(&context, &file_root, &resolved, &body, "", None)?;
    if let Some(location) = mounted {
        let menu_title = text(parameters, "menuTitle");
        let mut attributes = vec![("location", location)];
        if !menu_title.is_empty() {
            attributes.push(("menu-title", menu_title));
        }
        extend_subscreens(&context, root, &parent, &name, false, &attributes, true)?;
    }
    let mut out = saved;
    out.insert("rootId".into(), Value::string(file_root.id.clone()));
    out.insert("path".into(), Value::string(relative));
    out.insert("upstreamParent".into(), Value::Bool(upstream));
    Ok(out)
}

/// The text of a new screen titled `title`: the gallery's `archetype` (one of [`ARCHETYPES`], from the example
/// component) with its menu title set, or an empty screen for any other value.
///
/// # Errors
///
/// Returns an error when the archetype is not in the example component.
pub(crate) fn archetype_text(context: &Context, archetype: &str, title: &str) -> Result<String, LibError> {
    if ARCHETYPES.contains(&archetype) {
        let gallery = context
            .factory
            .components()
            .iter()
            .find(|component| component.name == "example")
            .map(|component| component.location.join(format!("screen/Gallery/{archetype}.xml")));
        gallery
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| retitle(&text, title))
            .ok_or_else(|| LibError::new(format!("the {archetype} archetype is not in the example component")))
    } else {
        Ok(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<screen xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:noNamespaceSchemaLocation=\"http://moqui.org/xsd/mr-xml-screen.xsd\"\n        default-menu-title=\"{}\">\n    <widgets>\n    </widgets>\n</screen>\n",
            title.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
        ))
    }
}

/// An archetype's XML with `default-menu-title` set to `title`.
fn retitle(text: &str, title: &str) -> String {
    let escaped = crate::workspace::xml_attr(title);
    match moqui_lib::xml_edit::outline(text) {
        Ok(_) => moqui_lib::xml_edit::apply(
            text,
            &[moqui_lib::xml_edit::Op::SetAttribute {
                at: moqui_lib::xml_edit::Locator::Path(Vec::new()),
                name: "default-menu-title".into(),
                value: title.to_string(),
            }],
        )
        .map_or_else(|_| text.to_string(), |applied| applied.text),
        Err(_) => text.replacen("<screen ", &format!("<screen default-menu-title=\"{escaped}\" "), 1),
    }
}

/// A screen's name as a file and a menu name: letters, digits and `_`.
pub(crate) fn valid_screen_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_archetype_takes_its_new_title() {
        let text = "<screen default-menu-title=\"List\">\n    <widgets/>\n</screen>\n";
        assert_eq!(
            retitle(text, "Widgets"),
            "<screen default-menu-title=\"Widgets\">\n    <widgets/>\n</screen>\n"
        );
    }
    #[test]
    fn a_subscreen_is_mounted_by_a_screen_extend_made_new_or_there_already() {
        let location = "component://my-site/screen/Sales/Pack.xml";
        let made = mounted_text(None, "Pack", location, "Pack & ship").unwrap();
        let item = format!("<subscreens-item name=\"Pack\" location=\"{location}\" menu-title=\"Pack &amp; ship\"/>");
        assert!(made.starts_with("<?xml") && made.contains("<screen-extend "), "{made}");
        assert!(made.contains("<subscreens>") && made.contains(&item), "{made}");
        // a second one goes beside the first, and one mounted already is not mounted twice
        let two = mounted_text(Some(&made), "Ship", "component://my-site/screen/Sales/Ship.xml", "Ship").unwrap();
        assert_eq!(two.matches("<subscreens>").count(), 1, "{two}");
        assert!(two.contains(&item) && two.contains("name=\"Ship\""), "{two}");
        let again = mounted_text(Some(&two), "Pack", location, "Pack & ship").unwrap();
        assert_eq!(again.matches("name=\"Pack\"").count(), 1, "{again}");
        // one that mounts another screen keeps it: the new one takes another name
        let refused =
            mounted_text(Some(&two), "Pack", "component://my-site/screen/Other/Pack.xml", "Pack").unwrap_err();
        assert!(refused.to_string().contains(location), "{refused}");
        // its menu index is set without its location
        let outline = moqui_lib::xml_edit::outline(&two).unwrap();
        let ops = subscreens_ops(&outline, "Pack", false, &[("menu-index", "3".to_string())], true).unwrap();
        assert_eq!(ops.len(), 1);
    }
}
