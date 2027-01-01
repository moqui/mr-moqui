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

//! The files of a directory of this server and all below it, to copy them into a drive (`FileServices.import#Directory`, and
//! an archive once it is unpacked). No link is followed, so nothing outside the directory comes with it, and what stays
//! behind is said with its reason.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, HostObject, Value, ValueMap};

use crate::entity::EntityFacade;
use crate::resource::source::{ByteSource as _, FileSource};

/// How many of what stays behind are named; all are counted.
const LEFT_OUT_NAMED: usize = 100;

/// What one import takes at most, as a copy between drives does.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub entries: usize,
    pub depth: usize,
    pub bytes: u64,
}

const IMPORT: Limits = Limits {
    entries: 100_000,
    depth: 32,
    bytes: 4 * 1024 * 1024 * 1024,
};

/// The limit a directory is past.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Past {
    Entries,
    Depth,
    Bytes,
}

impl Past {
    fn message(self) -> &'static str {
        match self {
            Self::Entries => "Nothing was imported: one import takes at most 100000 files and folders",
            Self::Depth => "Nothing was imported: one import takes folders at most 32 deep",
            Self::Bytes => "Nothing was imported: one import takes at most 4 GB",
        }
    }
}

#[derive(Default)]
pub(crate) struct Tree {
    /// By the path below the directory, with `/` between names.
    pub files: Vec<(String, FileSource)>,
    /// The folders with nothing in them that comes along.
    pub empty_folders: Vec<String>,
    pub left_out: Vec<(String, &'static str)>,
    pub left_out_count: usize,
    pub bytes: u64,
}

impl Tree {
    fn leave_out(&mut self, path: String, reason: &'static str) {
        self.left_out_count += 1;
        if self.left_out.len() < LEFT_OUT_NAMED {
            self.left_out.push((path, reason));
        }
    }
}

/// What is under `root`, by name. Names that start with a dot only with `hidden`, as a drive on a directory leaves them out.
pub(crate) fn tree_of(root: &Path, hidden: bool, limits: Limits) -> Result<Tree, Past> {
    let mut tree = Tree::default();
    let mut entries = 0_usize;
    let mut waiting: Vec<(PathBuf, String, usize)> = vec![(root.to_path_buf(), String::new(), 0)];
    while let Some((folder, path, depth)) = waiting.pop() {
        let Ok(found) = std::fs::read_dir(&folder) else {
            tree.leave_out(path, "it cannot be read");
            continue;
        };
        let mut children: Vec<_> = Vec::new();
        for child in found {
            // counted as they are read: a folder may have any number
            entries += 1;
            if entries > limits.entries {
                return Err(Past::Entries);
            }
            match child {
                Ok(child) => children.push(child),
                Err(_) => tree.leave_out(path.clone(), "it cannot be read"),
            }
        }
        children.sort_by_key(std::fs::DirEntry::file_name);
        let mut is_empty = true;
        let mut below = Vec::new();
        for child in children {
            let name = child.file_name();
            let text = name.to_string_lossy();
            let at = if path.is_empty() {
                text.to_string()
            } else {
                format!("{path}/{text}")
            };
            if name.to_str().is_none() {
                tree.leave_out(at, "a name that is not UTF-8");
                continue;
            }
            if !hidden && text.starts_with('.') {
                tree.leave_out(at, "a hidden name");
                continue;
            }
            // of the entry itself, not of what a link leads to
            match child.file_type() {
                Ok(kind) if kind.is_dir() => {
                    if depth >= limits.depth {
                        return Err(Past::Depth);
                    }
                    is_empty = false;
                    below.push((child.path(), at, depth + 1));
                }
                Ok(kind) if kind.is_file() => match FileSource::open(child.path()) {
                    Ok(file) => {
                        tree.bytes = tree.bytes.saturating_add(file.len());
                        if tree.bytes > limits.bytes {
                            return Err(Past::Bytes);
                        }
                        is_empty = false;
                        tree.files.push((at, file));
                    }
                    Err(_) => tree.leave_out(at, "it cannot be read"),
                },
                Ok(_) => tree.leave_out(at, "a link or a special file"),
                Err(_) => tree.leave_out(at, "it cannot be read"),
            }
        }
        if is_empty && !path.is_empty() {
            tree.empty_folders.push(path);
        }
        waiting.extend(below.into_iter().rev());
    }
    Ok(tree)
}

pub(crate) fn register(map: &mut BTreeMap<&'static str, crate::extension::RustServiceFn>) -> Result<(), String> {
    crate::rust_service!(map, list_directory_tree)
}

type Map = BTreeMap<String, Value>;

/// `org.moqui.resource.FileServices.list#DirectoryTree`.
#[allow(clippy::cast_possible_wrap)]
fn list_directory_tree(params: &Map, _: &EntityFacade) -> Result<Map, LibError> {
    let location = params.get("location").map(to_plain_string).unwrap_or_default();
    let root = super::ExecutionContext::with_current(|ec| ec.factory().resource().get(&location))
        .ok_or_else(|| LibError::new("list#DirectoryTree needs an execution context"))?
        .map_err(|err| LibError::new(err.message().to_string()))?
        .file_path()
        .map(Path::to_path_buf)
        .ok_or_else(|| LibError::new(format!("{location} is not a directory of this server")))?;
    // one that cannot be listed is an error, not an empty one
    std::fs::read_dir(&root).map_err(|err| LibError::new(format!("{location}: {err}")))?;
    let hidden = matches!(params.get("includeHidden"), Some(Value::Bool(true)));
    let tree = match tree_of(&root, hidden, IMPORT) {
        Ok(tree) => tree,
        Err(past) => return Ok(Map::from([("problem".into(), Value::string(past.message()))])),
    };
    let row = |fields: [(&str, Value); 2]| {
        let mut map = ValueMap::default();
        for (name, value) in fields {
            map.insert(name.to_string(), value);
        }
        Value::Map(map)
    };
    let files = tree.files.into_iter().map(|(path, file)| {
        let content = crate::script::host::StreamBytes { source: Arc::new(file) };
        row([
            ("path", Value::String(path)),
            ("content", Value::Object(HostObject::new(content))),
        ])
    });
    let left_out = tree
        .left_out
        .into_iter()
        .map(|(path, reason)| row([("path", Value::String(path)), ("reason", Value::string(reason))]));
    Ok(Map::from([
        ("fileList".into(), Value::List(files.collect())),
        (
            "folderList".into(),
            Value::List(tree.empty_folders.into_iter().map(Value::String).collect()),
        ),
        ("leftOutList".into(), Value::List(left_out.collect())),
        ("leftOutCount".into(), Value::I64(tree.left_out_count as i64)),
        ("byteCount".into(), Value::I64(tree.bytes as i64)),
    ]))
}

#[cfg(test)]
#[path = "directory_tree_tests.rs"]
mod tests;
