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

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use sha2::{Digest, Sha256};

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
    /// Neither a file, a folder nor a link; or a folder the server cannot read; or a name that is not text.
    Special,
}

/// A path a run changed.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// Relative to the tree, with `/`.
    pub path: String,
    pub what: What,
    /// A file kept or changed whose permissions are not what they were.
    pub mode_changed: bool,
    /// The bytes of an added or modified file.
    pub size: u64,
}

/// A folder of copied files, deleted when it is dropped: a run's, from before its start to after its end.
#[derive(Debug)]
pub struct TreeCopy {
    pub dir: PathBuf,
    max_bytes: u64,
    /// The setting that bounds it, for the refusal.
    limit: &'static str,
    total: u64,
    entries: BTreeMap<String, Entry>,
}

impl Drop for TreeCopy {
    fn drop(&mut self) {
        remove_folder(&self.dir);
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
        let copy = Self {
            dir,
            max_bytes,
            limit,
            total: 0,
            entries: BTreeMap::new(),
        };
        set_mode(&copy.dir, 0o700).map_err(|err| format!("{}: {err}", copy.dir.display()))?;
        Ok(copy)
    }

    /// The bytes copied so far.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.total
    }

    /// The files and links put in it, by path.
    #[must_use]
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
        let tree = std::fs::canonicalize(tree).map_err(|err| format!("{}: {err}", tree.display()))?;
        // the directories of the tree seen to be its own, not links out of it
        let mut own: HashSet<PathBuf> = HashSet::new();
        for relative in listed {
            let Some(path) = plain(relative) else {
                continue;
            };
            let target = if into.is_empty() {
                relative.to_string()
            } else {
                format!("{into}/{relative}")
            };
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
                self.link(&target, link)?;
            } else if meta.is_file() {
                self.count(meta.len())?;
                let bytes = std::fs::read(&source).map_err(|err| format!("{relative}: {err}"))?;
                self.write(&target, &bytes, mode_of(&meta), meta.modified().ok())?;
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
        let at = self.dir.join(target);
        if let Some(parent) = Path::new(target).parent() {
            make_dirs(&self.dir, parent)?;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&link, &at).map_err(|err| format!("{target}: {err}"))?;
        #[cfg(not(unix))]
        let _ = at;
        self.entries.insert(target.to_string(), Entry::Link(link));
        Ok(())
    }

    fn write(&mut self, target: &str, bytes: &[u8], mode: u32, modified: Option<SystemTime>) -> Result<(), String> {
        use std::io::Write;
        let fault = |err: std::io::Error| format!("{target}: {err}");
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
        self.entries.insert(
            target.to_string(),
            Entry::File {
                size: bytes.len() as u64,
                modified: kept.modified().ok(),
                mode,
                sha256: Sha256::digest(bytes).into(),
            },
        );
        Ok(())
    }

    /// What tells this tree from another: a hash of each path with its text and permissions, or where its link leads.
    #[must_use]
    pub fn hash(&self) -> String {
        let mut hash = Sha256::new();
        for (path, entry) in &self.entries {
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

    /// What became of the tree, path by path, as the server finds it: no link followed, and no list of the run's read. For
    /// after the container has ended, when nothing writes here any more. A run that hides a change behind the old size and
    /// time of a file only loses that change.
    #[must_use]
    pub fn changes(&self) -> Vec<Change> {
        let mut found = BTreeMap::new();
        let mut pending = vec![self.dir.clone()];
        let mut changes = Vec::new();
        let mut note = |path: String, what: What, mode_changed: bool, size: u64| {
            changes.push(Change {
                path,
                what,
                mode_changed,
                size,
            });
        };
        while let Some(dir) = pending.pop() {
            let name = |path: &Path| {
                let relative = path.strip_prefix(&self.dir).unwrap_or(path);
                relative.to_string_lossy().replace('\\', "/")
            };
            let Ok(entries) = std::fs::read_dir(&dir) else {
                note(name(&dir), What::Special, false, 0);
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.is_dir() {
                    pending.push(path);
                } else if entry.file_name().to_str().is_none() {
                    note(name(&path), What::Special, false, 0);
                } else {
                    found.insert(name(&path), (path, meta));
                }
            }
        }
        for (path, (at, meta)) in &found {
            let before = self.entries.get(path);
            if meta.file_type().is_symlink() {
                let same =
                    matches!(before, Some(Entry::Link(link)) if std::fs::read_link(at).is_ok_and(|now| now == *link));
                if !same {
                    note(path.clone(), What::Link, false, 0);
                }
            } else if !meta.is_file() {
                note(path.clone(), What::Special, false, 0);
            } else if let Some(Entry::File {
                size,
                modified,
                mode,
                sha256,
            }) = before
            {
                let mode_changed = cfg!(unix) && mode_of(meta) != *mode;
                let same = meta.len() == *size
                    && ((modified.is_some() && meta.modified().ok() == *modified)
                        || file_hash(at).is_some_and(|now| now == *sha256));
                if !same {
                    note(path.clone(), What::Modified, mode_changed, meta.len());
                } else if mode_changed {
                    note(path.clone(), What::Mode, true, 0);
                }
            } else {
                note(path.clone(), What::Added, false, meta.len());
            }
        }
        for path in self.entries.keys().filter(|path| !found.contains_key(*path)) {
            note(path.clone(), What::Deleted, false, 0);
        }
        changes.sort_by(|one, other| one.path.cmp(&other.path));
        changes
    }

    /// The text of a file the run left at `path`, at most `max_bytes`: a plain file reached by plain folders, no link on the
    /// way. For after the container has ended.
    ///
    /// # Errors
    ///
    /// Why it is not read.
    pub fn read(&self, path: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
        let relative = plain(path).ok_or_else(|| format!("{path} is not a path of the tree"))?;
        let mut at = self.dir.clone();
        let mut parts = relative.components().peekable();
        while let Some(part) = parts.next() {
            at.push(part);
            let meta = std::fs::symlink_metadata(&at).map_err(|err| format!("{path}: {err}"))?;
            let right = if parts.peek().is_some() {
                meta.is_dir()
            } else {
                meta.is_file()
            };
            if !right {
                return Err(format!("{path} is not a plain file"));
            }
            if meta.is_file() && meta.len() > max_bytes {
                return Err(format!("{path} has {} bytes, more than {max_bytes}", meta.len()));
            }
        }
        std::fs::read(&at).map_err(|err| format!("{path}: {err}"))
    }
}

fn file_hash(path: &Path) -> Option<[u8; 32]> {
    let mut file = std::fs::File::open(path).ok()?;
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

/// Delete `dir` with what is in it. A run may have left folders its owner, this server, cannot list: they are opened first.
pub(crate) fn remove_folder(dir: &Path) {
    let gone = |result: &std::io::Result<()>| match result {
        Ok(()) => true,
        Err(err) => err.kind() == std::io::ErrorKind::NotFound,
    };
    if gone(&std::fs::remove_dir_all(dir)) {
        return;
    }
    let mut pending = vec![dir.to_path_buf()];
    while let Some(at) = pending.pop() {
        let _ = set_mode(&at, 0o700);
        for entry in std::fs::read_dir(&at).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                pending.push(entry.path());
            }
        }
    }
    let again = std::fs::remove_dir_all(dir);
    if !gone(&again) {
        if let Err(err) = again {
            tracing::warn!("Dev AIDE: a run's folder {} was not deleted: {err}", dir.display());
        }
    }
}

/// The bytes the files under `dir` take on the disk, no link followed; each entry counts for at least half a kilobyte, so
/// files with nothing in them count too. Stops once it is past `enough`.
#[must_use]
pub(crate) fn folder_bytes(dir: &Path, enough: u64) -> u64 {
    let mut total = 0u64;
    let mut pending = vec![dir.to_path_buf()];
    while let Some(at) = pending.pop() {
        for entry in std::fs::read_dir(&at).into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            #[cfg(unix)]
            let bytes = std::os::unix::fs::MetadataExt::blocks(&meta).saturating_mul(512);
            #[cfg(not(unix))]
            let bytes = meta.len();
            total = total.saturating_add(bytes.max(512));
            if meta.is_dir() {
                pending.push(entry.path());
            }
        }
        if total > enough {
            break;
        }
    }
    total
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
    fn place(&self, component: &Loaded) -> String {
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
fn swapped(dir: &Path, swaps: &[Swap]) -> PathBuf {
    let Some(top) = git_top(dir) else {
        return dir.to_path_buf();
    };
    swaps
        .iter()
        .find(|swap| swap.main == top)
        .and_then(|swap| Some(swap.worktree.join(dir.strip_prefix(&top).ok()?)))
        .unwrap_or_else(|| dir.to_path_buf())
}

/// A name that usually holds a secret: an untracked one stays out of a run even when no ignore rule names it.
fn secret_name(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    name.starts_with(crate::confine::ENV_PREFIX)
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
        || name.starts_with("credentials")
        || matches!(extension, "pem" | "key" | "p12" | "pfx" | "jks")
}

/// What git lists in `dir`, relative to it: its tracked files, and its untracked ones that nothing ignores, less those
/// with a secret's name.
pub(crate) fn listed(git: &Git, dir: &Path) -> Result<Vec<String>, String> {
    let out = git
        .read(
            dir,
            &["ls-files", "-z", "-t", "--cached", "--others", "--exclude-standard"],
        )
        .map_err(|err| format!("{}: {err}", dir.display()))?;
    // each is a letter that says how git knows it, a space and the path; `?` is an untracked one
    Ok(out
        .split('\0')
        .filter_map(|line| line.split_once(' '))
        .filter(|(tag, path)| *tag != "?" || !secret_name(path))
        .map(|(_, path)| path.to_string())
        .collect())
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
        if plain(output).is_some() {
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
    if top == checkout.top {
        committed_conf(copy, git, &top, &mut framework)?;
    }
    copy.add(&top, framework.iter().map(String::as_str), "")?;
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
            let files = if git_top(&component.dir).is_some() {
                listed(git, &swapped(&component.dir, swaps))?
            } else {
                Vec::new()
            };
            copy.add(
                &swapped(&component.dir, swaps),
                files.iter().map(String::as_str),
                &place,
            )?;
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
            let files = files_under(&component.dir, &path);
            copy.add(&component.dir, files.iter().map(String::as_str), &place)?;
        }
    }
    Ok(made)
}

/// Put the conf files that differ from the last commit in `copy` as they were committed, and take the untracked ones out of
/// `framework`: what a developer wrote in one may be a password.
fn committed_conf(copy: &mut TreeCopy, git: &Git, top: &Path, framework: &mut Vec<String>) -> Result<(), String> {
    let run = |args: &[&str]| {
        git.run(top, Mode::Read, args, &[], None)
            .and_then(|out| out.checked(args[0]))
            .map(|out| out.stdout)
            .map_err(|err| err.to_string())
    };
    let tracked = run(&["ls-tree", "-r", "-z", "--name-only", "HEAD", "--", CONF])?;
    let tracked: BTreeSet<&str> = tracked.split('\0').filter(|path| !path.is_empty()).collect();
    framework.retain(|path| !path.starts_with(&format!("{CONF}/")) || tracked.contains(path.as_str()));
    let changed = run(&["diff", "--name-only", "-z", "HEAD", "--", CONF])?;
    for path in changed.split('\0').filter(|path| tracked.contains(path)) {
        copy.put(path, run(&["show", &format!("HEAD:{path}")])?.as_bytes())?;
    }
    Ok(())
}

#[cfg(all(test, unix))]
#[path = "tree_tests.rs"]
pub(crate) mod tests;
