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

//! The process stories of the components this server has loaded, as a server without Dev AIDE reads them
//! (plans/archive/Dev-HEMP.md H40). A component and a story are named, never placed: the component is looked up among
//! the loaded ones and the story among the files of its `hemp/story/`, and the file read is the one listed there, so no
//! part of a name becomes a path. A file has to be where it is listed (a link to another place is refused), a regular
//! file of at most [`MAX_FILE_BYTES`], and UTF-8 text. The files are read each time they are asked for: a dev
//! instance's change, and a component's update brings others.

use std::io::Read;
use std::path::{Path, PathBuf};

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::vfs;

use super::StoryFiles;
use crate::hemp::HEMP_DIR;

/// The most bytes of a story or an `actors.xml` that is read. The longest of the components here has 11,000.
pub const MAX_FILE_BYTES: u64 = 256 * 1024;

/// The most stories of a component that are listed.
pub const MAX_STORIES: usize = 1000;

/// The directory of the stories under `hemp/`.
const STORY_DIR: &str = "story";

/// The actors of a set, under `hemp/`.
const ACTORS: &str = "actors.xml";

/// A loaded component that has a `hemp/` directory.
#[derive(Clone, Debug)]
struct Loaded {
    component: String,
    location: PathBuf,
    /// Its stories by path under `hemp/`, sorted.
    stories: Vec<String>,
}

/// The sets of the loaded components, in load order.
#[derive(Clone, Debug)]
pub struct LoadedSets {
    sets: Vec<Loaded>,
}

impl LoadedSets {
    /// The components `factory` has loaded that have a `hemp/` directory, on disk or in the binary.
    #[must_use]
    pub fn of(factory: &ExecutionContextFactory) -> Self {
        Self::at(
            factory
                .components()
                .iter()
                .map(|component| (component.name.clone(), component.location.clone())),
        )
    }

    /// The components of these names and directories that have a `hemp/` directory.
    pub(super) fn at(components: impl IntoIterator<Item = (String, PathBuf)>) -> Self {
        Self {
            sets: components
                .into_iter()
                .filter(|(_, location)| vfs::is_dir(location.join(HEMP_DIR)))
                .map(|(component, location)| Loaded {
                    component,
                    stories: stories_in(&location),
                    location,
                })
                .collect(),
        }
    }

    fn set(&self, component: &str) -> Option<&Loaded> {
        self.sets.iter().find(|set| set.component == component)
    }

    /// The path under `hemp/` of the story `name` of `component`, `None` when that component has no story of the name.
    #[must_use]
    pub fn story(&self, component: &str, name: &str) -> Option<&str> {
        let stories = &self.set(component)?.stories;
        stories
            .iter()
            .map(String::as_str)
            .find(|path| super::story_name(path) == name)
    }

    /// The text of the file `path` under the `hemp/` of `component`; `None` when it is not there.
    ///
    /// # Errors
    ///
    /// Why the file is not read, for the person who asked: no path of the server is in it.
    pub fn read(&self, component: &str, path: &str) -> Result<Option<String>, String> {
        let Some(set) = self.set(component) else {
            return Ok(None);
        };
        // only what is listed, and the actors
        if path != ACTORS && !set.stories.iter().any(|story| story == path) {
            return Ok(None);
        }
        let file = set.location.join(HEMP_DIR).join(path);
        if !vfs::is_file(&file) {
            return Ok(None);
        }
        in_place(&set.location, path)?;
        let failed = |err: std::io::Error| {
            tracing::error!("HEMP: {} was not read: {err}", file.display());
            "the file could not be read".to_string()
        };
        let mut bytes = Vec::new();
        vfs::open(&file)
            .and_then(|open| open.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes))
            .map_err(failed)?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(format!("the file is larger than {} KB", MAX_FILE_BYTES / 1024));
        }
        let text = String::from_utf8(bytes).map_err(|_| "the file is not UTF-8 text".to_string())?;
        Ok(Some(text.trim_start_matches('\u{feff}').to_string()))
    }
}

/// The stories of the component at `location`, by path under its `hemp/`, sorted.
fn stories_in(location: &Path) -> Vec<String> {
    let entries = vfs::read_dir(location.join(HEMP_DIR).join(STORY_DIR)).unwrap_or_default();
    let mut stories: Vec<String> = entries
        .into_iter()
        .filter(vfs::DirEntry::is_file)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.strip_suffix(".xml").is_some_and(super::valid_name))
        .map(|name| format!("{STORY_DIR}/{name}"))
        .collect();
    stories.sort();
    stories.truncate(MAX_STORIES);
    stories
}

/// Refuse the file `path` under the `hemp/` of the component at `location` when the disk has it somewhere else: a link in
/// its place, or in that of its directory. A file built into the binary is where it is listed.
fn in_place(location: &Path, path: &str) -> Result<(), String> {
    let file = location.join(HEMP_DIR).join(path);
    if vfs::is_from_overlay(&file) {
        return Ok(());
    }
    let real = std::fs::canonicalize(&file);
    let expected = std::fs::canonicalize(location).map(|location| location.join(HEMP_DIR).join(path));
    match (real, expected) {
        (Ok(real), Ok(expected)) if real == expected => Ok(()),
        _ => Err("the file is a link to another place".to_string()),
    }
}

impl StoryFiles for LoadedSets {
    fn components(&self) -> Vec<String> {
        self.sets.iter().map(|set| set.component.clone()).collect()
    }

    fn stories(&self, component: &str) -> Vec<String> {
        self.set(component).map(|set| set.stories.clone()).unwrap_or_default()
    }

    fn text(&self, component: &str, path: &str) -> Option<String> {
        self.read(component, path).unwrap_or_else(|problem| {
            tracing::warn!("HEMP: {component}:{path} is not read: {problem}");
            None
        })
    }
}

#[cfg(test)]
#[path = "components_tests.rs"]
mod tests;
