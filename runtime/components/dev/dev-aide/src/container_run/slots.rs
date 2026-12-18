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

//! The build slots of agents: the named volumes that their builds have as `target`, so that the next one builds only what
//! changed. A slot is one person's for one repository, as a build could leave another's a changed artifact; when there are
//! as many as may be (`agent-build-slots`), the one longest unused is emptied for who comes next. One build at a time writes
//! a slot.
//!
//! What is in a volume is the work of code that an agent may have written, so the server takes nothing it says: whose it is, is
//! in its labels, and what was built in it in a record of the server's own ([`Record`]), under the runtime's `tmp`, which no
//! container has.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use moqui_git::ci::driver::docker::DockerHost;
use moqui_lib::docker::VolumeInfo;
use moqui_lib::sync::lock;
use serde::{Deserialize, Serialize};

use super::{folder, LocalEngine, LABEL_USER};

/// A slot's volume's name starts so.
pub const NAME_PREFIX: &str = "moqui-agent-build-";
/// The label that makes a volume a slot: the top of the main tree that it is for.
pub const LABEL_BUILDS: &str = "moqui.devaide.builds";
/// The label that says where the runtime of its server is.
pub const LABEL_RUNTIME_DIR: &str = "moqui.devaide.runtime-dir";
/// How long a slot that nobody builds in stays.
const KEPT_UNUSED: Duration = Duration::from_secs(14 * 24 * 3600);

/// When a file or folder of a build's tree was last another, by its path: what its text (a folder's names) hashes to, and
/// the time it was given ([`super::tree::TreeCopy::stamp`]).
pub(crate) type Stamps = BTreeMap<String, Stamp>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stamp {
    pub hash: String,
    /// Nanoseconds since 1970.
    pub modified: u64,
}

/// What the server knows of a slot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Record {
    /// When it was last built in, in seconds since 1970.
    pub used: u64,
    /// The tree that was last built in it; empty when that is not known, so that the next build takes every file as changed.
    pub stamps: Stamps,
    /// The `moqui` it holds, by the hash of the files it was built from ([`super::session::moqui_hash`]).
    pub moqui: Option<String>,
    /// How many files its builds made in it ([`super::Target::files_now`]).
    #[serde(default)]
    pub files: u64,
    /// It is to be emptied: it took more than it may, or its disk was full.
    pub spent: bool,
}

/// Whose a slot is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Owner<'a> {
    pub user: &'a str,
    /// The top of the main tree built in, a worktree's as well.
    pub root: &'a Path,
}

/// Who has a slot now: at most one build, and any number that run a `moqui` in it, whose hashes are there.
#[derive(Clone, Debug, Default)]
struct Held {
    build: bool,
    readers: Vec<String>,
}

impl Held {
    fn is_free(&self) -> bool {
        !self.build && self.readers.is_empty()
    }
}

static HELD: Mutex<BTreeMap<String, Held>> = Mutex::new(BTreeMap::new());
/// Held while slots are given out or taken away.
static GIVING: Mutex<()> = Mutex::new(());

fn held(volume: &str) -> Held {
    lock(&HELD).get(volume).cloned().unwrap_or_default()
}

/// A slot that a run has, until it is dropped.
#[derive(Debug)]
pub(crate) struct Slot {
    pub volume: String,
    /// A folder on the disk the volume is on, to ask what is free there.
    pub disk: Option<PathBuf>,
    record: PathBuf,
    /// The `moqui` that a run has of it; `None` for a build.
    reads: Option<String>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut all = lock(&HELD);
        if let Some(held) = all.get_mut(&self.volume) {
            match &self.reads {
                None => held.build = false,
                Some(moqui) => {
                    if let Some(at) = held.readers.iter().position(|reads| reads == moqui) {
                        held.readers.swap_remove(at);
                    }
                }
            }
            if held.is_free() {
                all.remove(&self.volume);
            }
        }
    }
}

impl Slot {
    fn new(runtime: &Path, volume: &VolumeInfo, reads: Option<&str>) -> Self {
        {
            let mut all = lock(&HELD);
            let held = all.entry(volume.name.clone()).or_default();
            match reads {
                None => held.build = true,
                Some(moqui) => held.readers.push(moqui.to_string()),
            }
        }
        Self {
            disk: disk_of(Path::new(&volume.mountpoint)),
            record: record_file(runtime, &volume.name),
            volume: volume.name.clone(),
            reads: reads.map(str::to_string),
        }
    }

    /// What was built in it before. From now until [`Self::end`] its tree is not known: a build that the server does not see
    /// the end of may have left anything.
    ///
    /// # Errors
    ///
    /// When that cannot be written down.
    pub(crate) fn begin(&self) -> Result<Record, String> {
        let before = read(&self.record).unwrap_or_default();
        let unknown = Record {
            used: now(),
            stamps: Stamps::new(),
            ..before.clone()
        };
        write(&self.record, &unknown)?;
        Ok(before)
    }

    /// The kept `moqui`s that a build which had `before` leaves where they are: that one, which a run that begins meanwhile is
    /// given, and those that runs have now.
    pub(crate) fn needed(&self, before: &Record) -> Vec<String> {
        let mut needed = held(&self.volume).readers;
        needed.extend(before.moqui.clone());
        needed.sort();
        needed.dedup();
        needed
    }

    /// Keep what a build left in it.
    pub(crate) fn end(&self, record: Record) {
        let record = Record { used: now(), ..record };
        if let Err(err) = write(&self.record, &record) {
            tracing::warn!("Dev AIDE: the next build in {} builds it all again: {err}", self.volume);
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn records_dir(runtime: &Path) -> PathBuf {
    super::agent::agent_dir(runtime).join("builds")
}

fn record_file(runtime: &Path, volume: &str) -> PathBuf {
    records_dir(runtime).join(format!("{volume}.json"))
}

fn read(file: &Path) -> Option<Record> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

fn write(file: &Path, record: &Record) -> Result<(), String> {
    let fault = |err: std::io::Error| format!("{}: {err}", file.display());
    if let Some(dir) = file.parent() {
        super::private_dir(dir)?;
    }
    let text = serde_json::to_vec(record).map_err(|err| err.to_string())?;
    let part = file.with_extension("part");
    std::fs::write(&part, text)
        .and_then(|()| std::fs::rename(&part, file))
        .map_err(fault)
}

/// The nearest folder above a volume that says what is free on its disk: Docker's own is shut to this user.
pub(super) fn disk_of(mountpoint: &Path) -> Option<PathBuf> {
    let mut folders = mountpoint.ancestors().filter(|dir| dir.is_absolute());
    folders
        .find(|dir| folder::free_bytes(dir).is_some())
        .map(Path::to_path_buf)
}

/// The slots on `host`: those of the server of `runtime`, and those of any other.
fn all_slots(host: &DockerHost, runtime: &Path) -> Result<(Vec<VolumeInfo>, Vec<VolumeInfo>), String> {
    let found = host
        .list_volumes(&[LABEL_BUILDS.to_string()])
        .map_err(|err| err.to_string())?;
    let (key, server) = (super::runtime_key(runtime), super::server_id());
    let has = |volume: &VolumeInfo, label: &str, value: &String| volume.labels.get(label) == Some(value);
    Ok(found
        .into_iter()
        // an engine that reads no filter lists every volume
        .filter(|volume| volume.labels.contains_key(LABEL_BUILDS))
        .partition(|volume| has(volume, super::LABEL_RUNTIME, &key) && has(volume, super::LABEL_SERVER, &server)))
}

/// The slots of the server of `runtime` on `host`.
fn slots(host: &DockerHost, runtime: &Path) -> Result<Vec<VolumeInfo>, String> {
    all_slots(host, runtime).map(|(own, _)| own)
}

/// Whether the server of a slot is no more, as of a checkout or a test's runtime that was deleted: its runtime is not there.
pub(super) fn left_behind(volume: &VolumeInfo) -> bool {
    let dir = volume.labels.get(LABEL_RUNTIME_DIR).map(Path::new);
    dir.is_some_and(|dir| dir.is_absolute() && matches!(dir.try_exists(), Ok(false)))
}

/// Empty a slot that nothing holds, by removing its volume.
fn remove(host: &DockerHost, runtime: &Path, volume: &str) -> Result<(), String> {
    host.remove_volume(volume).map_err(|err| err.to_string())?;
    let _ = std::fs::remove_file(record_file(runtime, volume));
    Ok(())
}

/// A slot for a build of `owner`'s: theirs when one is free, else a new one while there are fewer than `most`, else the place
/// of the one that has not been used the longest. `None` when that has to wait: theirs is being built in, and there is no room
/// for a second, which never costs another person theirs; or all are in use.
///
/// # Errors
///
/// When the engine refuses.
pub(crate) fn take(
    engine: &LocalEngine,
    runtime: &Path,
    owner: Owner<'_>,
    most: usize,
) -> Result<Option<Slot>, String> {
    let _one = lock(&GIVING);
    let host = &engine.host;
    // what a server that stopped left running still writes its slot, and the engine keeps that
    super::sweep_containers(engine, runtime);
    let root = owner.root.display().to_string();
    let mut all: Vec<(VolumeInfo, Record)> = slots(host, runtime)?
        .into_iter()
        .map(|volume| {
            let record = read(&record_file(runtime, &volume.name)).unwrap_or_default();
            (volume, record)
        })
        .collect();
    // one that the engine does not let go stays, and is asked again
    let emptied = |volume: &str| {
        held(volume).is_free()
            && match remove(host, runtime, volume) {
                Ok(()) => true,
                Err(err) => {
                    tracing::warn!("Dev AIDE: the build slot {volume} was not emptied: {err}");
                    false
                }
            }
    };
    all.retain(|(volume, record)| !record.spent || !emptied(&volume.name));
    let is_theirs = |volume: &VolumeInfo| {
        volume.labels.get(LABEL_USER).map(String::as_str) == Some(owner.user)
            && volume.labels.get(LABEL_BUILDS) == Some(&root)
    };
    // the one last built in has the most of what the next build needs
    all.sort_by_key(|(_, record)| std::cmp::Reverse(record.used));
    let free = all
        .iter()
        .find(|(volume, record)| is_theirs(volume) && !held(&volume.name).build && !record.spent);
    if let Some((volume, _)) = free {
        return Ok(Some(Slot::new(runtime, volume, None)));
    }
    while all.len() >= most.max(1) {
        if all.iter().any(|(volume, _)| is_theirs(volume)) {
            return Ok(None);
        }
        let Some(longest) = all.iter().rposition(|(volume, _)| emptied(&volume.name)) else {
            return Ok(None);
        };
        all.remove(longest);
    }
    let name = super::run_name(NAME_PREFIX).map_err(|err| err.to_string())?;
    let mut labels = super::labels(runtime, &name, owner.user);
    labels.push((LABEL_BUILDS.to_string(), root));
    let dir = std::fs::canonicalize(runtime).unwrap_or_else(|_| runtime.to_path_buf());
    labels.push((LABEL_RUNTIME_DIR.to_string(), dir.display().to_string()));
    host.create_volume(&name, &labels).map_err(|err| err.to_string())?;
    let made = host
        .inspect_volume(&name)
        .map_err(|err| err.to_string())?
        .ok_or_else(|| format!("the volume {name} is not there after it was made"))?;
    Ok(Some(Slot::new(runtime, &made, None)))
}

/// The slot of `user` that holds the `moqui` of the hash `moqui`, kept from being emptied while it is held.
pub(crate) fn with_moqui(engine: &LocalEngine, runtime: &Path, user: &str, moqui: &str) -> Option<Slot> {
    let _one = lock(&GIVING);
    let found = match slots(&engine.host, runtime) {
        Ok(found) => found,
        Err(err) => {
            tracing::warn!("Dev AIDE: the build slots on {} were not listed: {err}", engine.name());
            return None;
        }
    };
    let volume = found.iter().find(|volume| {
        volume.labels.get(LABEL_USER).map(String::as_str) == Some(user)
            && read(&record_file(runtime, &volume.name))
                .is_some_and(|record| record.moqui.as_deref() == Some(moqui) && !record.spent)
    })?;
    Some(Slot::new(runtime, volume, Some(moqui)))
}

/// Whether any slot of the server of `runtime` holds a `moqui`, by its own records: what the engine is not asked for.
pub(crate) fn any_moqui(runtime: &Path) -> bool {
    let records = std::fs::read_dir(records_dir(runtime)).into_iter().flatten().flatten();
    records
        .filter_map(|entry| read(&entry.path()))
        .any(|record| record.moqui.is_some())
}

/// Empty the slots nobody has now that take more than `most_bytes`, were not built in for [`KEPT_UNUSED`], have no record, or
/// are more than `most`; those of a server whose runtime was deleted; and delete the records of those that are gone. One that
/// does not go is logged.
pub(crate) fn sweep(engines: &[LocalEngine], runtime: &Path, most: usize, most_bytes: u64) {
    let _one = lock(&GIVING);
    let (mut there, mut known) = (Vec::new(), true);
    for engine in engines {
        let host: &Arc<DockerHost> = &engine.host;
        let (found, others) = match all_slots(host, runtime) {
            Ok(found) => found,
            Err(err) => {
                tracing::warn!("Dev AIDE: the build slots on {} were not listed: {err}", engine.name());
                known = false;
                continue;
            }
        };
        for volume in others.iter().filter(|volume| left_behind(volume)) {
            if let Err(err) = host.remove_volume(&volume.name) {
                tracing::warn!(
                    "Dev AIDE: the build slot {} of a deleted runtime stays: {err}",
                    volume.name
                );
            }
        }
        if found.is_empty() {
            continue;
        }
        let sizes = host.volume_sizes().unwrap_or_else(|err| {
            tracing::warn!("Dev AIDE: what the build slots on {} take: {err}", engine.name());
            BTreeMap::new()
        });
        let mut all: Vec<(String, Option<Record>)> = found
            .into_iter()
            .map(|volume| {
                let record = read(&record_file(runtime, &volume.name));
                (volume.name, record)
            })
            .collect();
        all.sort_by_key(|(_, record)| std::cmp::Reverse(record.as_ref().map(|record| record.used)));
        for (at, (volume, record)) in all.into_iter().enumerate() {
            let size = sizes.get(&volume).copied().unwrap_or_default();
            let stays = record.is_some_and(|record| {
                !record.spent && now().saturating_sub(record.used) < KEPT_UNUSED.as_secs() && size <= most_bytes
            });
            if (stays && at < most) || !held(&volume).is_free() {
                there.push(volume);
                continue;
            }
            match remove(host, runtime, &volume) {
                Ok(()) => tracing::info!(
                    "Dev AIDE: the build slot {volume} was emptied ({} MB)",
                    size / 1_048_576
                ),
                Err(err) => {
                    tracing::warn!("Dev AIDE: the build slot {volume} was not emptied: {err}");
                    there.push(volume);
                }
            }
        }
    }
    if !known || engines.is_empty() {
        // a record says what is in a volume that may be there
        return;
    }
    for entry in std::fs::read_dir(records_dir(runtime)).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !there.iter().any(|volume| name == format!("{volume}.json")) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(all(test, unix))]
#[path = "slots_tests.rs"]
mod tests;
