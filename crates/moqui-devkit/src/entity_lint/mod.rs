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

//! Model-only entity checks (plans/archive/Data-Model-Review.md §7 F1 and F2). The two baselines have different lifetimes:
//! retire lint findings during cleanup, but keep each compatibility snapshot fixed for the life of its release.

mod compatibility;
mod data;
mod rules;

use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;

use moqui_core::context::ExecutionContextFactory;
use moqui_db::dialect::Dialects;
use moqui_lib::error::Error;
use moqui_lib::node::MNode;
use serde::{Deserialize, Serialize};

use crate::index::MemoryIndex;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Baseline {
    components: BTreeSet<String>,
    guarded_entities: BTreeSet<String>,
    violations: BTreeSet<String>,
}

/// A command checks or writes one kind of file. Baselines cannot excuse storage incompatibilities.
pub enum Mode<'a> {
    Lint(Option<&'a Path>),
    WriteBaseline(&'a Path),
    /// Write a snapshot; with a base snapshot, leave out the entities it holds alike and name it.
    Snapshot(&'a Path, Option<&'a Path>),
    Compare(&'a Path),
}

#[derive(Default)]
pub struct Report {
    pub errors: BTreeSet<String>,
    pub review: BTreeSet<String>,
    pub known: usize,
    pub retired: usize,
}

impl Report {
    fn check(&mut self, known: &BTreeSet<String>) {
        self.retired = known.difference(&self.errors).count();
        self.known = known.len() - self.retired;
        self.errors.retain(|key| !known.contains(key));
    }
}

fn read<T: serde::de::DeserializeOwned>(file: &Path) -> Result<T, Error> {
    let bytes = std::fs::read(file).map_err(|err| Error::new(format!("{}: {err}", file.display())))?;
    serde_json::from_slice(&bytes).map_err(|err| Error::new(format!("{}: {err}", file.display())))
}

// Never truncate a prior release or replace the baseline being checked by mistake.
fn write(file: &Path, data: &impl Serialize) -> Result<(), Error> {
    let mut bytes = serde_json::to_vec_pretty(data).map_err(|err| Error::new(err.to_string()))?;
    bytes.push(b'\n');
    std::fs::File::create_new(file)
        .and_then(|mut out| out.write_all(&bytes))
        .map_err(|err| Error::new(format!("{}: {err}", file.display())))
}

/// Run on the same model-only factory as `moqui refs`. Fail closed on incomplete inputs so that a broken definition
/// or a skipped reference cannot disappear into a baseline.
pub fn run(factory: &ExecutionContextFactory, mode: Mode<'_>) -> Result<Report, Error> {
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let components = factory
        .components()
        .iter()
        .map(|component| component.name.clone())
        .collect();
    let conf = MNode::parse_shared("moqui-conf", &factory.conf_text())?;
    let dialects = Dialects::load(&conf)?;
    facade.with_model(|model| {
        if !model.problems().is_empty() || model.entities().is_empty() {
            return Err(Error::new(format!(
                "incomplete entity model: {}",
                model.problems().join("\n")
            )));
        }
        match mode {
            Mode::Lint(_) | Mode::WriteBaseline(_) => {
                let index = MemoryIndex::build(factory);
                if !index.problems.is_empty() {
                    return Err(Error::new(format!("incomplete reference index: {:?}", index.problems)));
                }
                let mut report = rules::lint(model, &index);
                rules::storage_rules(model, &dialects, &mut report);
                data::check(factory, model, &mut report)?;
                if let Mode::WriteBaseline(path) = mode {
                    report.known = report.errors.len();
                    write(
                        path,
                        &Baseline {
                            components,
                            guarded_entities: model
                                .entities()
                                .iter()
                                .filter(|e| rules::is_guarded(&e.full_name))
                                .map(|e| e.full_name.clone())
                                .collect(),
                            violations: std::mem::take(&mut report.errors),
                        },
                    )?;
                } else if let Mode::Lint(Some(path)) = mode {
                    let baseline: Baseline = read(path)?;
                    if baseline.components != components {
                        return Err(Error::new(format!("{}: different component set", path.display())));
                    }
                    for name in &baseline.guarded_entities {
                        if model.entity_full(name).is_none() && rules::is_guarded(name) {
                            report.errors.insert(format!("removed-guarded-entity {name}"));
                        }
                    }
                    report.check(&baseline.violations);
                }
                Ok(report)
            }
            Mode::Snapshot(path, base) => {
                let mut current = compatibility::snapshot(model, components, &dialects)?;
                if let Some(base) = base {
                    let name = base
                        .file_name()
                        .and_then(|n| n.to_str())
                        .filter(|_| base.parent() == path.parent())
                        .ok_or_else(|| {
                            Error::new(format!("{}: a base is a file beside the snapshot", base.display()))
                        })?;
                    current = current.over(&compatibility::Snapshot::read(base)?, name)?;
                }
                current.write(path)?;
                Ok(Report::default())
            }
            Mode::Compare(path) => {
                let current = compatibility::snapshot(model, components, &dialects)?;
                Ok(compatibility::compare(&compatibility::Snapshot::read(path)?, &current))
            }
        }
    })
}

#[cfg(test)]
mod tests;
