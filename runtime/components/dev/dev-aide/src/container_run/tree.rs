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

//! The tree a container run works on: files copied into a new folder of the server's, which the container has as its
//! working directory, and what the run did to it, read from the folder once the container has ended.
//!
//! Only files that git lists are copied (tracked, and untracked but not ignored), so the runtime's `.env`, its database,
//! its certificates and every `.git` are never in it, whatever is in the checkout; and the generated files a boot needs, from
//! a fixed rule ([`generated`]). A live tree is never mounted: what git ignores is in it. Nothing made inside is taken at its
//! word: the server compares the folder with what it put there itself ([`TreeCopy::changes`]) and follows no link.

// hemp: dev-aide:process/AgentContainer
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use sha2::{Digest, Sha256};

use super::base::{Base, InTree, Kind};
use super::folder::{self, Left, Met, Size};
use super::seen;
use super::slots::{Stamp, Stamps};
use crate::git::{Git, Mode};
use crate::roots::git_top;

/// A file or link of a copy, as the server put it there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    File {
        size: u64,
        modified: Option<SystemTime>,
        mode: u32,
        sha256: [u8; 32],
    },
    Link(PathBuf),
}

/// What a run did to one path of its copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum What {
    Added,
    Modified,
    Deleted,
    /// The same text, with other permissions.
    Mode,
    /// A link, new or leading elsewhere than before.
    Link,
    /// What never comes back: neither a file, a folder nor a link; a folder the server cannot list; a file that runs as
    /// another user (setuid, setgid); a name that is not text, or a path longer than the system opens.
    Special,
}

/// A path a run changed.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// Relative to the tree, with `/`.
    pub path: String,
    pub what: What,
    /// A file kept or changed whose permissions are not what they were, or an added one that may be executed.
    pub mode_changed: bool,
    /// The bytes of an added or modified file.
    pub size: u64,
}

/// The most changes of a run the server holds, and the most bytes of their paths.
const MOST_CHANGES: usize = 200_000;
const MOST_CHANGES_BYTES: usize = 64 * 1024 * 1024;
/// How long the server looks through what a run left.
const CHANGES: Duration = Duration::from_secs(30);

/// What hears each file that is put in a copy: its path in its tree, what it is, and what is in it.
type Told<'t> = &'t mut dyn FnMut(&str, Kind, &[u8]);

/// A folder of copied files, deleted when it is dropped: a run's, from before its start to after its end.
#[derive(Debug)]
pub struct TreeCopy {
    pub dir: PathBuf,
    max_bytes: u64,
    /// The setting that bounds it, for the refusal.
    limit: &'static str,
    total: u64,
    entries: BTreeMap<String, Entry>,
    /// What tells each of them and their folders as the server left them, for a build ([`Self::stamp`]).
    left: BTreeMap<String, Left>,
    /// A container that may still write it was not seen to end ([`Self::hold`]).
    held: AtomicBool,
    /// Nothing is written: only what would be there is known ([`Self::unwritten`]).
    unwritten: bool,
    /// The hash of a file that is as it was when it was last read is not made again ([`Self::recalling`]).
    recalls: bool,
}

impl Drop for TreeCopy {
    fn drop(&mut self) {
        if self.unwritten {
            return;
        }
        if self.held.load(Ordering::Relaxed) {
            tracing::warn!(
                "Dev AIDE: the run's folder {} is left to the sweep: its container was not seen to end",
                self.dir.display()
            );
            return;
        }
        if remove_folder(&self.dir) {
            super::unmark(&self.dir);
        }
    }
}

/// `path` as a relative path of plain names, none of them `.git`.
fn plain(path: &str) -> Option<&Path> {
    let path = Path::new(path);
    let mut parts = path.components().peekable();
    parts.peek()?;
    parts
        .all(|part| matches!(part, Component::Normal(name) if name != ".git"))
        .then_some(path)
}

/// Make `parent` (relative) under `dest`, a directory at a time, never through a link.
fn make_dirs(dest: &Path, parent: &Path) -> Result<(), String> {
    let mut at = dest.to_path_buf();
    for part in parent.components() {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(format!("{} is not a directory in the copy", at.display())),
            Err(_) => std::fs::create_dir(&at).map_err(|err| format!("{}: {err}", at.display()))?,
        }
    }
    Ok(())
}

#[cfg(unix)]
fn mode_of(meta: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn mode_of(_meta: &std::fs::Metadata) -> u32 {
    0o644
}

fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}

impl TreeCopy {
    /// A new, empty folder at `dir`, of the server's OS user alone, for at most `max_bytes` (the setting `limit`).
    ///
    /// # Errors
    ///
    /// When it is there already or cannot be made.
    pub fn new(dir: PathBuf, max_bytes: u64, limit: &'static str) -> Result<Self, String> {
        std::fs::create_dir(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        let mut copy = Self::unwritten(max_bytes, limit);
        copy.dir = dir;
        copy.unwritten = false;
        set_mode(&copy.dir, 0o700).map_err(|err| format!("{}: {err}", copy.dir.display()))?;
        Ok(copy)
    }

    /// A copy of which nothing is written: for what the tree would be ([`Self::hash`]), with no folder and no copying.
    #[must_use]
    pub fn unwritten(max_bytes: u64, limit: &'static str) -> Self {
        Self {
            dir: PathBuf::new(),
            max_bytes,
            limit,
            total: 0,
            entries: BTreeMap::new(),
            left: BTreeMap::new(),
            held: AtomicBool::new(false),
            unwritten: true,
            recalls: false,
        }
    }

    /// The same, for a page that shows whether a tree is another now ([`super::seen`]).
    #[must_use]
    pub(crate) fn recalling(mut self) -> Self {
        self.recalls = self.unwritten;
        self
    }

    /// A container writes it, or may: it is not deleted with this, and the sweep deletes it once the container is gone.
    /// `false` once the container was seen to end.
    /// Whether one held it before.
    pub fn hold(&self, held: bool) -> bool {
        self.held.swap(held, Ordering::Relaxed)
    }

    /// Whether a container that may write it was not seen to end ([`Self::hold`]).
    pub fn is_held(&self) -> bool {
        self.held.load(Ordering::Relaxed)
    }

    /// The hash of the file that the server put at `path`; `None` for a link, or when it put none there.
    pub fn file_before(&self, path: &str) -> Option<&[u8; 32]> {
        match self.entries.get(path)? {
            Entry::File { sha256, .. } => Some(sha256),
            Entry::Link(_) => None,
        }
    }

    /// The bytes copied so far.
    #[cfg(all(test, unix))]
    pub fn bytes(&self) -> u64 {
        self.total
    }

    /// The files and links put in it, by path.
    pub fn entries(&self) -> &BTreeMap<String, Entry> {
        &self.entries
    }

    fn count(&mut self, bytes: u64) -> Result<(), String> {
        self.total = self.total.saturating_add(bytes);
        if self.total > self.max_bytes {
            return Err(format!(
                "the files come to more than {} MB, the most a run's copy may hold (dev-aide {})",
                self.max_bytes / (1024 * 1024),
                self.limit
            ));
        }
        Ok(())
    }

    /// Copy the files of `tree` that `listed` names to `into` (a folder of the copy, "" for its top): never a path with a
    /// `.git` part, nor one whose directory leads out of the tree by a link; a link is copied as a link, never followed; a
    /// directory (a submodule) and a file that is gone are left out, and so is a path that is there already.
    ///
    /// # Errors
    ///
    /// When the files come to more than the copy may hold, or one could not be copied.
    pub fn add<'a>(
        &mut self,
        tree: &Path,
        listed: impl IntoIterator<Item = &'a str>,
        into: &str,
    ) -> Result<(), String> {
        self.add_told(tree, listed, into, None)
    }

    /// [`Self::add`], with `told` hearing each file it has put there: its path in `tree` and what is in it.
    fn add_told<'a>(
        &mut self,
        tree: &Path,
        listed: impl IntoIterator<Item = &'a str>,
        into: &str,
        mut told: Option<Told<'_>>,
    ) -> Result<(), String> {
        let tree = std::fs::canonicalize(tree).map_err(|err| format!("{}: {err}", tree.display()))?;
        // the directories of the tree seen to be its own, not links out of it
        let mut own: HashSet<PathBuf> = HashSet::new();
        for relative in listed {
            let Some(path) = plain(relative) else {
                continue;
            };
            let target = below(into, relative);
            let source = tree.join(path);
            let (Ok(meta), Some(parent)) = (std::fs::symlink_metadata(&source), source.parent()) else {
                continue;
            };
            if meta.is_dir() || self.entries.contains_key(&target) {
                continue;
            }
            if !own.contains(parent) {
                if !std::fs::canonicalize(parent).is_ok_and(|parent| parent.starts_with(&tree)) {
                    continue;
                }
                own.insert(parent.to_path_buf());
            }
            if meta.file_type().is_symlink() {
                let link = std::fs::read_link(&source).map_err(|err| format!("{relative}: {err}"))?;
                if let Some(told) = &mut told {
                    told(relative, Kind::Link, link.as_os_str().as_encoded_bytes());
                }
                self.link(&target, link)?;
            } else if meta.is_file() {
                self.count(meta.len())?;
                let mode = mode_of(&meta);
                let recalls = self.recalls && told.is_none();
                if let Some(sha256) = recalls.then(|| seen::recall(&source, &meta)).flatten() {
                    let entry = Entry::File {
                        size: meta.len(),
                        modified: meta.modified().ok(),
                        mode,
                        sha256,
                    };
                    self.entries.insert(target, entry);
                    continue;
                }
                let bytes = std::fs::read(&source).map_err(|err| format!("{relative}: {err}"))?;
                let kind = if mode & 0o100 == 0 {
                    Kind::File
                } else {
                    Kind::Executable
                };
                if let Some(told) = &mut told {
                    told(relative, kind, &bytes);
                }
                self.write(&target, &bytes, mode, meta.modified().ok())?;
                if let (true, Some(Entry::File { sha256, .. })) = (recalls, self.entries.get(&target)) {
                    seen::remember(&source, &meta, *sha256);
                }
            }
        }
        Ok(())
    }

    /// Put `text` at `path` in place of a file that would come from a tree.
    ///
    /// # Errors
    ///
    /// When it cannot be written.
    pub fn put(&mut self, path: &str, text: &[u8]) -> Result<(), String> {
        self.count(text.len() as u64)?;
        self.write(path, text, 0o644, None)
    }

    fn link(&mut self, target: &str, link: PathBuf) -> Result<(), String> {
        if !self.unwritten {
            if let Some(parent) = Path::new(target).parent() {
                make_dirs(&self.dir, parent)?;
            }
            #[cfg(unix)]
            std::os::unix::fs::symlink(&link, self.dir.join(target)).map_err(|err| format!("{target}: {err}"))?;
        }
        self.entries.insert(target.to_string(), Entry::Link(link));
        Ok(())
    }

    fn write(&mut self, target: &str, bytes: &[u8], mode: u32, modified: Option<SystemTime>) -> Result<(), String> {
        use std::io::Write;
        let fault = |err: std::io::Error| format!("{target}: {err}");
        let entry = |modified: Option<SystemTime>| Entry::File {
            size: bytes.len() as u64,
            modified,
            mode,
            sha256: Sha256::digest(bytes).into(),
        };
        if self.unwritten {
            self.entries.insert(target.to_string(), entry(modified));
            return Ok(());
        }
        if let Some(parent) = Path::new(target).parent() {
            make_dirs(&self.dir, parent)?;
        }
        let at = self.dir.join(target);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&at)
            .map_err(fault)?;
        file.write_all(bytes).map_err(fault)?;
        // the time is kept, so a build in the run sees which files changed
        if let Some(modified) = modified {
            file.set_modified(modified).map_err(fault)?;
        }
        drop(file);
        set_mode(&at, mode).map_err(fault)?;
        let kept = std::fs::symlink_metadata(&at).map_err(fault)?;
        self.entries.insert(target.to_string(), entry(kept.modified().ok()));
        Ok(())
    }

    /// Make the folder `path`, empty, where the server mounts something.
    ///
    /// # Errors
    ///
    /// When something else is there, as a link of a tree may be.
    pub fn folder(&self, path: &str) -> Result<(), String> {
        make_dirs(&self.dir, Path::new(path))
    }

    /// Give each file and folder the time it has for a build that goes on from the one before: its time of then (`known`) when
    /// it is what it was, and now when it is not. cargo goes by these times, and those of the trees do not say it: a worktree's
    /// files are all new, and one that was changed long ago is older than a build of the main tree's. The times given. From now
    /// on [`Self::touched`] says what was not left alone, so nothing more is put in the tree.
    ///
    /// # Errors
    ///
    /// When one cannot be set.
    pub fn stamp(&mut self, known: &Stamps) -> Result<Stamps, String> {
        let nanos = |time: SystemTime| {
            time.duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |since| u64::try_from(since.as_nanos()).unwrap_or(u64::MAX))
        };
        let now = nanos(SystemTime::now());
        let stamped = |path: &str, hash: String| Stamp {
            modified: known
                .get(path)
                .filter(|before| before.hash == hash)
                .map_or(now, |before| before.modified),
            hash,
        };
        let set = |path: &str, stamp: &Stamp| {
            let at = self.dir.join(path);
            let time = SystemTime::UNIX_EPOCH + Duration::from_nanos(stamp.modified);
            std::fs::File::open(&at)
                .and_then(|file| file.set_modified(time))
                .and_then(|()| std::fs::symlink_metadata(&at)?.modified())
                .map_err(|err| format!("{path}: {err}"))
        };
        let hex = |hash: &[u8]| {
            hash.iter()
                .take(16)
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        };
        let mut stamps = Stamps::new();
        // a folder's own time tells a build script that looks at it which names are in it
        let mut folders: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for path in self.entries.keys() {
            let mut name = path.as_str();
            while let Some((folder, child)) = name.rsplit_once('/') {
                if !folders.entry(folder).or_default().insert(child) {
                    break;
                }
                name = folder;
            }
        }
        for (folder, names) in folders {
            let mut hash = Sha256::new();
            for name in names {
                hash.update(name.as_bytes());
                hash.update(b"\0");
            }
            stamps.insert(folder.to_string(), stamped(folder, hex(&hash.finalize())));
        }
        let mut times = Vec::new();
        for (path, entry) in &self.entries {
            if let Entry::File { sha256, .. } = entry {
                let stamp = stamped(path, hex(sha256));
                times.push((path.clone(), set(path, &stamp)?));
                stamps.insert(path.clone(), stamp);
            }
        }
        for (path, stamp) in stamps.iter().filter(|(path, _)| !self.entries.contains_key(*path)) {
            set(path, stamp)?;
        }
        for (path, time) in times {
            if let Some(Entry::File { modified, .. }) = self.entries.get_mut(&path) {
                *modified = Some(time);
            }
        }
        self.left = self.as_left()?;
        Ok(stamps)
    }

    /// [`Self::hash`] of the files alone whose path `is_of` takes.
    pub(super) fn hash_where(&self, is_of: impl Fn(&str) -> bool) -> String {
        hash_of(self.entries.iter().filter(|(path, _)| is_of(path)))
    }

    /// Whether the server put a file or link at `path`.
    pub(super) fn has(&self, path: &str) -> bool {
        self.entries.contains_key(path)
    }

    /// What tells this tree from another: a hash of each path with its text and permissions, or where its link leads.
    #[must_use]
    pub fn hash(&self) -> String {
        hash_of(self.entries.iter())
    }

    /// What tells the tree that a run of the specs of the component at `own` in it (`runtime/components/dev/example`) is given
    /// from another: [`Self::hash`] without the spec files (`*.spec.js`) in the `test` folders of the other components, which such
    /// a run never runs, and without the `hemp/review` files of any, which hold only the marks and notes of a review. The other
    /// components' libraries, fixtures and data stay in it, as a spec may load them, and so do the other `hemp/` files. So a run
    /// counts for a landing whose only other change is a spec of another component, or a mark made since.
    #[must_use]
    pub fn spec_hash(&self, own: &str) -> String {
        self.hash_where(|path| !others_spec(path, own) && !review_file(path))
    }

    /// [`Self::hash`] of the files `listed` alone, which came from one tree to `place`.
    fn part_hash(&self, listed: &[String], place: &str) -> String {
        let targets: BTreeSet<String> = listed.iter().map(|path| below(place, path)).collect();
        hash_of(targets.iter().filter_map(|target| self.entries.get_key_value(target)))
    }

    /// [`Left`] of each file, link and folder of the server's as it is now.
    fn as_left(&self) -> Result<BTreeMap<String, Left>, String> {
        let mut left = BTreeMap::new();
        let mut whole = true;
        let walked = folder::walk(&self.dir, Instant::now() + CHANGES, &mut |met| match met {
            Met::Entry(entry) => {
                if let Ok(path) = std::str::from_utf8(entry.path) {
                    if entry.is_dir() || self.entries.contains_key(path) {
                        left.insert(path.to_string(), entry.left());
                    }
                }
                true
            }
            // what is in it is not found, as if it was gone
            Met::Shut(_) => true,
            Met::TooMany => {
                whole = false;
                false
            }
        });
        walked.map_err(|err| format!("the run's folder: {err}"))?;
        if whole {
            Ok(left)
        } else {
            Err("the run's folder has more than the server looks through".to_string())
        }
    }

    /// The files, links and folders that a build did not leave alone since [`Self::stamp`], also one that is now as it was: cargo
    /// may have built what was there between, and [`Self::changes`] does not say it. A folder that only got or lost a name is
    /// left alone; one that was moved or put back is not, with all in it.
    ///
    /// # Errors
    ///
    /// As [`Self::changes`].
    pub(super) fn touched(&self) -> Result<Vec<String>, String> {
        let now = self.as_left()?;
        let mut moved: Vec<String> = Vec::new();
        let mut touched = Vec::new();
        for (path, left) in &self.left {
            let is_file = self.entries.contains_key(path);
            let same = now.get(path).is_some_and(|now| {
                // a name that comes or goes sets both times of its folder, and a move of the folder only the one
                let named = !is_file && now.inode == left.inode && now.changed == now.modified;
                (now.inode, now.changed) == (left.inode, left.changed) || named
            });
            if !same && !is_file {
                moved.push(format!("{path}/"));
            }
            // a folder comes before what is in it
            if !same || moved.iter().any(|folder| path.starts_with(folder)) {
                touched.push(path.clone());
            }
        }
        Ok(touched)
    }

    /// The files whose path `is_of` takes, with the time each came with.
    pub(super) fn files_where(&self, is_of: impl Fn(&str) -> bool) -> Vec<(&str, Option<SystemTime>)> {
        let files = self.entries.iter().filter_map(|(path, entry)| match entry {
            Entry::File { modified, .. } => Some((path.as_str(), *modified)),
            Entry::Link(_) => None,
        });
        files.filter(|(path, _)| is_of(path)).collect()
    }

    /// What became of the tree, path by path, as the server finds it: no link followed, and no list of the run's read. For
    /// after the container has ended, when nothing writes here any more. A run that hides a change behind the old size and
    /// time of a file only loses that change.
    ///
    /// # Errors
    ///
    /// When the run left more than the server looks through.
    pub fn changes(&self) -> Result<Vec<Change>, String> {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut shut: HashSet<String> = HashSet::new();
        let mut changes: Vec<Change> = Vec::new();
        let (mut held, mut whole) = (0usize, true);
        let walked = folder::walk(&self.dir, Instant::now() + CHANGES, &mut |met| {
            let change = match met {
                Met::Entry(entry) => self.change_of(entry, &mut seen),
                Met::Shut(path) => {
                    let path = String::from_utf8_lossy(path).into_owned();
                    shut.insert(path.clone());
                    Some(Change {
                        path,
                        what: What::Special,
                        mode_changed: false,
                        size: 0,
                    })
                }
                Met::TooMany => {
                    whole = false;
                    None
                }
            };
            if let Some(change) = change {
                held += change.path.len();
                whole &= changes.len() < MOST_CHANGES && held < MOST_CHANGES_BYTES;
                changes.push(change);
            }
            whole
        });
        walked.map_err(|err| format!("the run's folder: {err}"))?;
        if !whole {
            return Err(format!(
                "the run left more than the server looks through ({MOST_CHANGES} changed files, {} seconds)",
                CHANGES.as_secs()
            ));
        }
        for path in self.entries.keys() {
            // what is in a folder that cannot be listed is not known to be gone
            let hidden = || {
                let folders = path.rmatch_indices('/').map(|(at, _)| &path[..at]);
                folders.chain([""]).any(|dir| shut.contains(dir))
            };
            if !seen.contains(path.as_str()) && (shut.is_empty() || !hidden()) {
                changes.push(Change {
                    path: path.clone(),
                    what: What::Deleted,
                    mode_changed: false,
                    size: 0,
                });
            }
        }
        changes.sort_by(|one, other| one.path.cmp(&other.path));
        Ok(changes)
    }

    /// What became of `entry`, when it is not as the server put it there; an entry of the server's is put in `seen`.
    fn change_of<'a>(&'a self, entry: &folder::Entry<'_>, seen: &mut HashSet<&'a str>) -> Option<Change> {
        if entry.is_dir() {
            return None;
        }
        let changed = |what, mode_changed, size| {
            Some(Change {
                path: String::from_utf8_lossy(entry.path).into_owned(),
                what,
                mode_changed,
                size,
            })
        };
        let known = std::str::from_utf8(entry.path).ok();
        let before = known.and_then(|path| self.entries.get_key_value(path));
        if let Some((path, _)) = before {
            seen.insert(path);
        }
        if let Some(link) = entry.link() {
            let same = matches!(before, Some((_, Entry::Link(to))) if *to == link);
            return if same { None } else { changed(What::Link, false, 0) };
        }
        if !entry.is_file() || entry.mode() & 0o6000 != 0 || !known.is_some_and(|path| path.len() <= folder::PATH_BYTES)
        {
            return changed(What::Special, false, 0);
        }
        let Some((
            _,
            Entry::File {
                size,
                modified,
                mode,
                sha256,
            },
        )) = before
        else {
            return changed(What::Added, cfg!(unix) && entry.mode() & 0o111 != 0, entry.size());
        };
        let mode_changed = cfg!(unix) && entry.mode() & 0o777 != *mode;
        let same = entry.size() == *size
            && ((modified.is_some() && entry.modified() == *modified)
                || entry.open().and_then(file_hash).is_some_and(|now| now == *sha256));
        if !same {
            changed(What::Modified, mode_changed, entry.size())
        } else if mode_changed {
            changed(What::Mode, true, 0)
        } else {
            None
        }
    }

    /// The text of a file the run left at `path`, at most `max_bytes`: a plain file reached by plain folders, no link on the
    /// way. For after the container has ended.
    ///
    /// # Errors
    ///
    /// Why it is not read.
    pub fn read(&self, path: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
        use std::io::Read;
        if plain(path).is_none() {
            return Err(format!("{path} is not a path of the tree"));
        }
        let file = folder::open_file(&self.dir, path).map_err(|err| format!("{path}: {err}"))?;
        let mut bytes = Vec::new();
        file.take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|err| format!("{path}: {err}"))?;
        if bytes.len() as u64 > max_bytes {
            return Err(format!("{path} has more than {max_bytes} bytes"));
        }
        Ok(bytes)
    }
}

/// `path` under `place`, a folder of the tree or "" for its top.
fn below(place: &str, path: &str) -> String {
    if place.is_empty() {
        path.to_string()
    } else {
        format!("{place}/{path}")
    }
}

fn hash_of<'a>(entries: impl Iterator<Item = (&'a String, &'a Entry)>) -> String {
    let mut hash = Sha256::new();
    for (path, entry) in entries {
        hash.update(path.as_bytes());
        match entry {
            Entry::File { mode, sha256, .. } => {
                hash.update(if mode & 0o100 == 0 { b"\0f" } else { b"\0x" });
                hash.update(sha256);
            }
            Entry::Link(link) => {
                hash.update(b"\0l");
                hash.update(link.as_os_str().as_encoded_bytes());
            }
        }
        hash.update(b"\0");
    }
    hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The hash of what is in `file`.
fn file_hash(mut file: std::fs::File) -> Option<[u8; 32]> {
    let mut hash = Sha256::new();
    let mut part = vec![0u8; 64 * 1024];
    loop {
        match std::io::Read::read(&mut file, &mut part).ok()? {
            0 => break,
            read => hash.update(&part[..read]),
        }
    }
    Some(hash.finalize().into())
}

/// Delete `dir` with what is in it, whatever a run made of it, and answer whether it is gone. What stays is logged, and is
/// the sweep's.
pub(crate) fn remove_folder(dir: &Path) -> bool {
    match folder::remove(dir) {
        Ok(()) => true,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && !dir.exists() => true,
        Err(err) => {
            tracing::warn!("Dev AIDE: a run's folder {} was not deleted: {err}", dir.display());
            false
        }
    }
}

/// What the files under `dir` take on the disk, no link followed and a file with more names than one counted once, or at least
/// that it is more than `enough`.
pub(super) fn folder_bytes(dir: &Path, enough: u64, until: Instant) -> Size {
    let mut size = Size::Bytes(0);
    let mut shared = HashSet::new();
    let walked = folder::walk(dir, until, &mut |met| match (met, &mut size) {
        (Met::Entry(entry), Size::Bytes(total)) => {
            if entry.shared().is_none_or(|file| shared.insert(file)) {
                *total = total.saturating_add(entry.bytes());
            }
            *total <= enough
        }
        (Met::TooMany, size) => {
            *size = Size::Late;
            false
        }
        (_, size) => {
            *size = Size::Unknown;
            false
        }
    });
    walked.map_or(Size::Unknown, |()| size)
}

// ---- the checkout ----

/// The components every run's tree has, with what they and the one asked for declare: what a boot and the dev tools need.
/// Most components declare no `depends-on` on these.
const ALWAYS: [&str; 4] = ["framework", "webroot", "tools", "dev-aide"];

/// Where a component that is not under the checkout (a root elsewhere) goes in the tree.
const ELSEWHERE: &str = "runtime/components/addon";

/// The runtime's conf files, whose local changes (a datasource's password) stay out of a run.
const CONF: &str = "runtime/conf";

/// A loaded component, by its real directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Loaded {
    pub name: String,
    pub dir: PathBuf,
    pub depends_on: Vec<String>,
}

/// The checkout this server runs from.
#[derive(Clone, Debug)]
pub(crate) struct Checkout {
    pub top: PathBuf,
    pub loaded: Vec<Loaded>,
}

/// A session's worktree, which stands in for its main tree.
#[derive(Clone, Debug)]
pub(crate) struct Swap {
    pub main: PathBuf,
    pub worktree: PathBuf,
}

impl Checkout {
    /// The checkout of `framework`'s directory with the loaded components.
    ///
    /// # Errors
    ///
    /// When the framework is not in a git checkout of mr-moqui (an installed server has none).
    pub(crate) fn of(framework: &Path, components: &[moqui_core::context::ComponentInfo]) -> Result<Self, String> {
        let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let framework = real(framework);
        let place = Path::new(moqui_core::context::layout::REPO_FRAMEWORK);
        let top = framework
            .ancestors()
            .nth(place.components().count())
            .filter(|top| framework.ends_with(place) && crate::roots::is_repository(top))
            .ok_or("This server does not run from a git checkout of mr-moqui, which a run's tree is made from")?;
        Ok(Self {
            top: top.to_path_buf(),
            loaded: components
                .iter()
                .map(|component| Loaded {
                    name: component.name.clone(),
                    dir: real(&component.location),
                    depends_on: component.depends_on.clone(),
                })
                .collect(),
        })
    }

    /// Whether a component is the framework repository's own, not of a repository beside it.
    fn is_frameworks(&self, component: &Loaded) -> bool {
        git_top(&component.dir).is_some_and(|top| top == self.top)
    }

    /// The components a run for `asked` needs: [`ALWAYS`], it, and what it and they declare; `None` when that cannot be
    /// known, which is all of them: none is asked for, one named is not loaded, or it is a repository of its own that
    /// declares nothing (most that need others do not say so).
    fn needed(&self, asked: Option<&str>) -> Option<BTreeSet<&str>> {
        let find = |name: &str| self.loaded.iter().find(|component| component.name == name);
        let asked = find(asked?)?;
        if asked.depends_on.is_empty() && !self.is_frameworks(asked) {
            return None;
        }
        let mut needed = BTreeSet::new();
        let mut pending = vec![asked];
        pending.extend(ALWAYS.iter().filter_map(|name| find(name)));
        while let Some(component) = pending.pop() {
            if needed.insert(component.name.as_str()) {
                for name in &component.depends_on {
                    pending.push(find(name)?);
                }
            }
        }
        Some(needed)
    }

    /// The folder of a component in the tree: where it is in the checkout, so paths in a run's output are the host's.
    pub(super) fn place(&self, component: &Loaded) -> String {
        match component.dir.strip_prefix(&self.top) {
            Ok(relative) => relative.to_string_lossy().replace('\\', "/"),
            Err(_) => format!("{ELSEWHERE}/{}", component.name),
        }
    }

    /// The folder of `component` in the tree.
    pub(crate) fn place_of(&self, component: &str) -> Option<String> {
        self.loaded
            .iter()
            .find(|loaded| loaded.name == component)
            .map(|loaded| self.place(loaded))
    }
}

/// `dir` in the session's worktree of its repository, or itself: a worktree of the framework has none of the repositories
/// that are inside its checkout.
pub(super) fn swapped(dir: &Path, swaps: &[Swap]) -> PathBuf {
    let Some(top) = git_top(dir) else {
        return dir.to_path_buf();
    };
    swaps
        .iter()
        .find(|swap| swap.main == top)
        .and_then(|swap| Some(swap.worktree.join(dir.strip_prefix(&top).ok()?)))
        .unwrap_or_else(|| dir.to_path_buf())
}

/// Whether a file's name is one that usually holds a secret ([`moqui_lib::proposal::secret_name`]): an untracked one stays out of
/// a run even when no ignore rule names it.
pub(crate) use moqui_lib::proposal::secret_name;

/// What git lists in a folder, relative to it.
#[derive(Debug, Default)]
pub(crate) struct Listed {
    pub files: Vec<String>,
    /// The untracked ones with a secret's name, which are not among them.
    pub left_out: Vec<String>,
}

impl Listed {
    /// A line for each file left out, by its path under `place`.
    pub(crate) fn notes(&self, place: &str) -> Vec<String> {
        self.left_out.iter().map(|path| left_out(place, path)).collect()
    }
}

/// The line that says a file is not in the tree, so a run that misses it is not read as a fault.
fn left_out(place: &str, path: &str) -> String {
    format!(
        "{} is not in the tree: git does not track it, and its name is usually a secret's",
        below(place, path)
    )
}

/// What git lists in `dir`: its tracked files, and its untracked ones that nothing ignores, those with a secret's name apart.
pub(crate) fn listed(git: &Git, dir: &Path) -> Result<Listed, String> {
    let out = git
        .read(
            dir,
            &["ls-files", "-z", "-t", "--cached", "--others", "--exclude-standard"],
        )
        .map_err(|err| format!("{}: {err}", dir.display()))?;
    let mut listed = Listed::default();
    // each is a letter that says how git knows it, a space and the path; `?` is an untracked one
    for (tag, path) in out.split('\0').filter_map(|line| line.split_once(' ')) {
        let to = if tag == "?" && secret_name(path) {
            &mut listed.left_out
        } else {
            &mut listed.files
        };
        to.push(path.to_string());
    }
    Ok(listed)
}

/// The generated files a boot needs, which git ignores: the browser and server libraries that a component's
/// `build/js-build.json` declares, and the vault's browser module. Each is a file or a folder relative to the component.
fn generated(component: &Loaded) -> Vec<String> {
    let mut paths = Vec::new();
    if component.name == "webroot" {
        for name in ["moqui_vault.wasm", "moqui_vault.wasm.json"] {
            paths.push(format!("screen/webroot/js/vault/{name}"));
        }
    }
    let build = std::fs::read_to_string(component.dir.join("build/js-build.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    if let Some(output) = build.as_ref().and_then(|build| build["output"].as_str()) {
        // the folder the builds write is named so; a declaration that names another does not bring that one
        if plain(output).is_some_and(|output| output.ends_with("libs")) {
            paths.push(output.to_string());
            paths.push("script/libs".to_string());
        }
    }
    paths
}

/// The files under `path` of `dir` (itself when it is a file), relative to `dir`, no link followed.
fn files_under(dir: &Path, path: &str) -> Vec<String> {
    let mut files = Vec::new();
    let mut pending = vec![path.to_string()];
    while let Some(at) = pending.pop() {
        match std::fs::symlink_metadata(dir.join(&at)) {
            Ok(meta) if meta.is_dir() => {
                for entry in std::fs::read_dir(dir.join(&at)).into_iter().flatten().flatten() {
                    if let Some(name) = entry.file_name().to_str() {
                        pending.push(format!("{at}/{name}"));
                    }
                }
            }
            Ok(_) => files.push(at),
            Err(_) => {}
        }
    }
    files
}

/// What a run's tree was made of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Made {
    /// The components beside the framework's own repository that are in it.
    pub components: Vec<String>,
    /// What is not in it and why, a line each.
    pub notes: Vec<String>,
    /// The session's worktrees that are in it.
    pub worktrees: Vec<InTree>,
}

/// The path in its component of the file at `path` in a tree, when that is one of the runtime's sets.
fn in_component(path: &str) -> Option<&str> {
    let mut parts = path.strip_prefix("runtime/components/")?.splitn(3, '/');
    parts.nth(2)
}

/// Whether `path` is a spec file (`*.spec.js`, of the server or the client, acceptance too) in the `test` folder of a component
/// of the runtime's sets other than the one at `own`.
pub(crate) fn others_spec(path: &str, own: &str) -> bool {
    let in_test = in_component(path).is_some_and(|path| path.starts_with("test/"));
    let own = own.trim_end_matches('/');
    !own.is_empty() && in_test && path.ends_with(".spec.js") && !path.starts_with(&format!("{own}/"))
}

/// Whether `path` is a component's record of a review (`hemp/review/<Story>.xml`): no spec reads one, and the pages that show
/// the results of the specs write there.
fn review_file(path: &str) -> bool {
    in_component(path).is_some_and(|path| path.starts_with("hemp/review/"))
}

/// Put the files `listed` of `dir`, which is in one of the worktrees of `swaps`, in `copy` at `place`, held against the
/// commit where the worktree left its main tree.
fn add_worktree(
    copy: &mut TreeCopy,
    git: &Git,
    swaps: &[Swap],
    dir: PathBuf,
    listed: &[String],
    place: &str,
) -> Result<InTree, String> {
    let swap = swaps
        .iter()
        .find(|swap| dir.starts_with(&swap.worktree))
        .ok_or_else(|| format!("{} is in no worktree", dir.display()))?;
    let mut base = Base::of(git, &dir, swap).map_err(|err| err.to_string());
    copy.add_told(
        &dir,
        listed.iter().map(String::as_str),
        place,
        Some(&mut |path, kind, bytes| {
            if let Ok(base) = &mut base {
                base.met(path, kind, bytes);
            }
        }),
    )?;
    Ok(InTree {
        hash: copy.part_hash(listed, place),
        changed: base.map(Base::changed),
        dir,
    })
}

/// [`add_worktree`] of the whole worktree `dir`, with nothing written.
pub(crate) fn look(git: &Git, swaps: &[Swap], dir: &Path, max_bytes: u64) -> Result<InTree, String> {
    let mut copy = TreeCopy::unwritten(max_bytes, "agent-run-disk-mb");
    let files = listed(git, dir)?.files;
    add_worktree(&mut copy, git, swaps, dir.to_path_buf(), &files, "")
}

/// Put a whole checkout in `copy`, for a run for the component `asked` (any when `None`): the framework's files, then those
/// of each component it needs ([`Checkout::needed`]), each from its own repository, with the session's worktrees (`swaps`) in
/// place of their main trees, and the generated files ([`generated`]) of the main trees. The conf files are as they were
/// committed.
///
/// # Errors
///
/// When git does not list a tree, the files come to more than the copy may hold, or the component asked for has none.
pub(crate) fn fill(
    copy: &mut TreeCopy,
    git: &Git,
    checkout: &Checkout,
    asked: Option<&str>,
    swaps: &[Swap],
) -> Result<Made, String> {
    let mut made = Made::default();
    let top = swapped(&checkout.top, swaps);
    let mut framework = listed(git, &top)?;
    made.notes.extend(framework.notes(""));
    if top == checkout.top {
        made.notes
            .extend(committed_conf(copy, git, &top, &mut framework.files)?);
    }
    if top == checkout.top {
        copy.add(&top, framework.files.iter().map(String::as_str), "")?;
    } else {
        let there = add_worktree(copy, git, swaps, top, &framework.files, "")?;
        made.worktrees.push(there);
    }
    let needed = checkout.needed(asked);
    for component in &checkout.loaded {
        if needed
            .as_ref()
            .is_some_and(|needed| !needed.contains(component.name.as_str()))
        {
            continue;
        }
        let place = checkout.place(component);
        if !checkout.is_frameworks(component) {
            let dir = swapped(&component.dir, swaps);
            let files = if git_top(&component.dir).is_some() {
                listed(git, &dir)?
            } else {
                Listed::default()
            };
            made.notes.extend(files.notes(&place));
            if dir == component.dir {
                copy.add(&dir, files.files.iter().map(String::as_str), &place)?;
            } else {
                let there = add_worktree(copy, git, swaps, dir, &files.files, &place)?;
                made.worktrees.push(there);
            }
            made.components.push(component.name.clone());
        }
        if !copy.entries.contains_key(&format!("{place}/component.xml")) {
            let why = format!(
                "{} is not in the tree: git lists no component.xml of it",
                component.name
            );
            if asked == Some(component.name.as_str()) {
                return Err(why);
            }
            made.notes.push(why);
            made.components.retain(|name| *name != component.name);
        }
        for path in generated(component) {
            let mut files = files_under(&component.dir, &path);
            files.retain(|file| {
                let keep = !secret_name(file);
                if !keep {
                    made.notes.push(left_out(&place, file));
                }
                keep
            });
            copy.add(&component.dir, files.iter().map(String::as_str), &place)?;
        }
    }
    Ok(made)
}

/// Put the conf files that differ from the last commit in `copy` as they were committed, and take the untracked ones out of
/// `framework`: what a developer wrote in one may be a password. A line for each.
fn committed_conf(
    copy: &mut TreeCopy,
    git: &Git,
    top: &Path,
    framework: &mut Vec<String>,
) -> Result<Vec<String>, String> {
    let run = |args: &[&str]| {
        git.run(top, Mode::Read, args, &[], None)
            .and_then(|out| out.checked(args[0]))
            .map(|out| out.stdout)
            .map_err(|err| err.to_string())
    };
    let tracked = run(&["ls-tree", "-r", "-z", "--name-only", "HEAD", "--", CONF])?;
    let tracked: BTreeSet<&str> = tracked.split('\0').filter(|path| !path.is_empty()).collect();
    let mut notes = Vec::new();
    framework.retain(|path| {
        let keep = !path.starts_with(&format!("{CONF}/")) || tracked.contains(path.as_str());
        if !keep {
            notes.push(format!("{path} is not in the tree: a conf file that is not committed"));
        }
        keep
    });
    let changed = run(&["diff", "--name-only", "-z", "HEAD", "--", CONF])?;
    for path in changed.split('\0').filter(|path| tracked.contains(path)) {
        copy.put(path, run(&["show", &format!("HEAD:{path}")])?.as_bytes())?;
        notes.push(format!("{path} is as it was committed, without its later changes"));
    }
    Ok(notes)
}

#[cfg(all(test, unix))]
#[path = "tree_tests.rs"]
pub(crate) mod tests;
