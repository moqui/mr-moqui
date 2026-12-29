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

//! The surface lock (docs/tools/Dev-AIDE.md, "The surface lock"): `moqui surface <component>` compares what a
//! component offers its callers with the six sorted text files of one fact a line in its `test/surface/` (entities,
//! services, screens, REST, authorizations, seed data), and `--write` writes them, so a diff of them is the list of facts that changed, and [`grade`] says
//! how much each change matters. It reads the model on a model-only boot, as `moqui autodoc` does: which component
//! defines what comes from the artifact index ([`owned`]), the details from the entity model, the service registry
//! and the screen definitions (with the forms typegen assembles), and the REST and data files of the component. It
//! leaves out what changes without changing behavior: descriptions, file paths, line numbers and usage counts.

pub mod data;
pub mod entities;
pub mod fact;
pub mod grade;
pub mod owned;
pub mod rest;
pub(crate) mod screens;
pub mod services;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_core::context::{Error, ExecutionContextFactory};
use moqui_core::screen::ScreenFacade;
use moqui_lib::node::MNode;

use crate::index::MemoryIndex;
use fact::{text_of, Fact};
use owned::Owned;

/// The surface files, in the order they are listed.
pub const FILES: [&str; 6] = [
    "entities.txt",
    "services.txt",
    "screens.txt",
    "rest.txt",
    "authz.txt",
    "seed.txt",
];

/// A component's surface: each file's text, and notes on what was left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Surface {
    pub files: Vec<(String, String)>,
    pub notes: Vec<String>,
}

impl Surface {
    /// The text of the file `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.files
            .iter()
            .find(|(file, _)| file == name)
            .map(|(_, text)| text.as_str())
    }

    /// Write the files into `dir`, making it. The names of the files whose text changed.
    ///
    /// # Errors
    ///
    /// When the directory or a file cannot be written.
    pub fn write(&self, dir: &Path) -> Result<Vec<String>, Error> {
        std::fs::create_dir_all(dir).map_err(|err| Error::new(format!("{}: {err}", dir.display())))?;
        let mut written = Vec::new();
        for (name, text) in &self.files {
            let path = dir.join(name);
            if std::fs::read_to_string(&path).ok().as_deref() == Some(text.as_str()) {
                continue;
            }
            std::fs::write(&path, text).map_err(|err| Error::new(format!("{}: {err}", path.display())))?;
            written.push(name.clone());
        }
        Ok(written)
    }

    /// The names of the files whose text in `dir` is not this surface's (missing ones too): what `--check` fails on.
    #[must_use]
    pub fn stale_in(&self, dir: &Path) -> Vec<String> {
        self.files
            .iter()
            .filter(|(name, text)| std::fs::read_to_string(dir.join(name)).ok().as_deref() != Some(text.as_str()))
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// Grade this surface against the files in `dir` (a missing file is empty): every fact that changed.
    #[must_use]
    pub fn graded_against(&self, dir: &Path) -> Vec<grade::Graded> {
        let mut out = Vec::new();
        for (name, text) in &self.files {
            let old = std::fs::read_to_string(dir.join(name)).unwrap_or_default();
            out.extend(grade::grade(name, &old, text));
        }
        out
    }
}

/// The XML files under `dir`, sorted, for a reader that must see them in one order.
fn xml_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|extension| extension == "xml") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Parse a file the surface reads, noting one that does not parse.
fn parsed(path: &Path, notes: &mut Vec<String>) -> Option<MNode> {
    match MNode::parse_file(path) {
        Ok(root) => Some(root),
        Err(err) => {
            notes.push(format!("{} did not parse: {err}", path.display()));
            None
        }
    }
}

/// The surface of the loaded component `component`. Needs an entered context with the service definitions loaded and
/// the memory index of the factory's files.
///
/// # Errors
///
/// When no component of the name is loaded.
pub fn generate(
    factory: &Arc<ExecutionContextFactory>,
    index: &MemoryIndex,
    component: &str,
) -> Result<Surface, Error> {
    let dir = factory
        .components()
        .iter()
        .find(|loaded| loaded.name == component)
        .map(|loaded| loaded.location.clone())
        .ok_or_else(|| Error::new(format!("no component {component} is loaded")))?;
    let owned = Owned::of(index, component);
    let mut notes = Vec::new();

    // screens, with their forms assembled as typegen assembles them
    let facade = ScreenFacade::of(factory);
    let mut defs = Vec::new();
    for location in owned.names("screen") {
        match facade.screen_def(factory, location) {
            Ok(def) => defs.push((location.to_string(), def)),
            Err(err) => notes.push(format!("screen {location} did not load: {err}")),
        }
    }
    let sources = crate::typegen::screen_sources(&facade, factory, &defs);
    let screens = screens::facts(&sources);

    // a service file is read on the first lookup of one of its names, as a call reads it: read each here, outside the
    // entity model's lock
    for name in owned.names("service") {
        let _ = moqui_core::service::define::find(name);
    }

    let mut rest = Vec::new();
    for path in xml_files(&dir.join("service")) {
        if path.to_string_lossy().ends_with(".rest.xml") {
            if let Some(root) = parsed(&path, &mut notes) {
                rest.extend(rest::facts(&root));
            }
        }
    }

    let (mut entities, mut service_facts, mut authz, mut seed) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let data_files: Vec<PathBuf> = xml_files(&dir.join("data"))
        .into_iter()
        .chain(xml_files(&dir.join("entity")))
        .collect();
    let mut with_model = |model: Option<&moqui_db::model::EntityModel>, notes: &mut Vec<String>| {
        service_facts = services::facts(&moqui_core::service::define::find, model, &owned, notes);
        let Some(model) = model else {
            notes.push("no entity model is loaded: entities, authz and seed are empty".to_string());
            return;
        };
        entities = entities::facts(model, &owned, notes);
        for path in &data_files {
            if let Some(root) = parsed(path, notes) {
                let (found_authz, found_seed) = data::facts(model, &root);
                authz.extend(found_authz);
                seed.extend(found_seed);
            }
        }
    };
    match factory.entity() {
        Some(entity) => entity.with_model(|model| with_model(Some(model), &mut notes)),
        None => with_model(None, &mut notes),
    }
    let texts: [&[Fact]; 6] = [&entities, &service_facts, &screens, &rest, &authz, &seed];
    notes.sort();
    notes.dedup();
    Ok(Surface {
        files: FILES
            .iter()
            .zip(texts)
            .map(|(name, facts)| ((*name).to_string(), text_of(facts)))
            .collect(),
        notes,
    })
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
