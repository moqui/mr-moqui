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

//! Paths, trees, commits and file history over any [`GitStore`]. Trees are decoded and written with `gix-object`
//! (whose entry order is git's), so the objects are byte for byte what `git` writes and a repository exported from the
//! database has the same commit ids.

use gix::bstr::{BString, ByteSlice};
use gix::objs::tree::{Entry, EntryKind, EntryMode};
use gix::objs::{Kind, Tree, WriteTo};
use gix::ObjectId;
use moqui_lib::object::Value;

use super::store::GitStore;
use moqui_core::context::{Error, ErrorKind};

/// Repositories are SHA-1.
pub(crate) const HASH: gix::hash::Kind = gix::hash::Kind::Sha1;

/// The trailer a commit names its Moqui user with, read back as a version's `userId`.
pub(crate) const USER_TRAILER: &str = "Moqui-User-Id: ";

/// How many times a commit is rebuilt on a fresh head when another writer moved the branch first.
const COMMIT_ATTEMPTS: usize = 4;

/// A commit's parts the provider reads.
#[derive(Clone, Debug)]
pub(crate) struct CommitInfo {
    pub id: ObjectId,
    pub tree: ObjectId,
    pub parents: Vec<ObjectId>,
    /// Author time, seconds since the epoch: when the change was written, as `git log` shows it. The committer time
    /// is the same for a commit made here, and later for a version replayed with its own date.
    pub seconds: i64,
    pub message: String,
}

/// One entry of a directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DirEntry {
    pub name: String,
    pub is_file: bool,
    pub id: ObjectId,
}

/// A change to a tree: put an entry (a blob, or a whole subtree on a move) at a path, or remove what is there.
#[derive(Clone, Debug)]
pub(crate) enum Edit {
    Put(Vec<String>, EntryKind, ObjectId),
    Remove(Vec<String>),
}

/// Who a commit is by.
#[derive(Clone, Debug)]
pub(crate) struct Author {
    pub name: String,
    pub email: String,
    pub user_id: Option<String>,
    /// The signature's time, seconds since the epoch; now when empty.
    pub seconds: Option<i64>,
}

impl Author {
    fn signature(&self) -> gix::actor::Signature {
        gix::actor::Signature {
            name: self.name.as_str().into(),
            email: self.email.as_str().into(),
            time: match self.seconds {
                Some(seconds) => gix::date::Time::new(seconds, 0),
                None => gix::date::Time::now_local_or_utc(),
            },
        }
    }
}

fn missing(id: &ObjectId) -> Error {
    Error::new(format!("git object {id} is missing"))
}

/// The content of an object that must be of `kind`.
pub(crate) fn object(store: &dyn GitStore, id: &ObjectId, kind: Kind) -> Result<Vec<u8>, Error> {
    let (found, data) = store.find(id)?.ok_or_else(|| missing(id))?;
    if found != kind {
        return Err(Error::new(format!("git object {id} is a {found}, not a {kind}")));
    }
    Ok(data)
}

pub(crate) fn read_tree(store: &dyn GitStore, id: &ObjectId) -> Result<Tree, Error> {
    let data = object(store, id, Kind::Tree)?;
    gix::objs::TreeRef::from_bytes(&data, HASH)
        .map(|tree| tree.into_owned())
        .map_err(|err| Error::new(format!("git tree {id}: {err}")))
}

pub(crate) fn read_commit(store: &dyn GitStore, id: &ObjectId) -> Result<CommitInfo, Error> {
    commit_of(store, id, &object(store, id, Kind::Commit)?)
}

/// The commit `id` of `store` whose content is `data`, with no parents where the store's history was cut
/// ([`GitStore::is_shallow`]): those are not there to be read.
pub(crate) fn commit_of(store: &dyn GitStore, id: &ObjectId, data: &[u8]) -> Result<CommitInfo, Error> {
    let mut commit = parse_commit(id, data)?;
    if !commit.parents.is_empty() && store.is_shallow(id)? {
        commit.parents.clear();
    }
    Ok(commit)
}

/// The commit `id` whose content is `data`, with the parents it names; [`commit_of`] knows which the store has not.
pub(crate) fn parse_commit(id: &ObjectId, data: &[u8]) -> Result<CommitInfo, Error> {
    let commit =
        gix::objs::CommitRef::from_bytes(data, HASH).map_err(|err| Error::new(format!("git commit {id}: {err}")))?;
    let seconds = commit
        .author()
        .ok()
        .and_then(|signature| signature.time().ok())
        .or_else(|| commit.committer().ok().and_then(|signature| signature.time().ok()))
        .map_or(0, |time| time.seconds);
    Ok(CommitInfo {
        id: *id,
        tree: commit.tree(),
        parents: commit.parents().collect(),
        seconds,
        message: commit.message.to_str_lossy().into_owned(),
    })
}

/// The full name of a branch's ref.
pub(crate) fn branch_ref(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

/// The commit a branch points to, or `None` for a branch with no commits yet.
pub(crate) fn head(store: &dyn GitStore, branch: &str) -> Result<Option<CommitInfo>, Error> {
    match store.read_ref(&branch_ref(branch))? {
        Some(id) => read_commit(store, &id).map(Some),
        None => Ok(None),
    }
}

/// The entry at `path` under the tree `root`: its mode and id. The empty path is the root tree itself.
pub(crate) fn resolve(
    store: &dyn GitStore,
    root: &ObjectId,
    path: &[String],
) -> Result<Option<(EntryMode, ObjectId)>, Error> {
    let mut current = (EntryMode::from(EntryKind::Tree), *root);
    for segment in path {
        if !current.0.is_tree() {
            return Ok(None);
        }
        let tree = read_tree(store, &current.1)?;
        let Some(entry) = tree.entries.iter().find(|entry| entry.filename == segment.as_bytes()) else {
            return Ok(None);
        };
        current = (entry.mode, entry.oid);
    }
    Ok(Some(current))
}

/// The entries of a tree, in git's order.
pub(crate) fn list(store: &dyn GitStore, tree: &ObjectId) -> Result<Vec<DirEntry>, Error> {
    Ok(read_tree(store, tree)?
        .entries
        .into_iter()
        .map(|entry| DirEntry {
            name: entry.filename.to_str_lossy().into_owned(),
            is_file: !entry.mode.is_tree(),
            id: entry.oid,
        })
        .collect())
}

fn write_tree(store: &dyn GitStore, tree: &Tree) -> Result<ObjectId, Error> {
    let mut buf = Vec::with_capacity(64 * tree.entries.len());
    tree.write_to(&mut buf)
        .map_err(|err| Error::new(format!("encoding a git tree: {err}")))?;
    store.write(Kind::Tree, &buf)
}

/// The most names in a path that is written.
const MAX_PATH_DEPTH: usize = 255;

/// Apply one edit below the tree `id` (`None`: no tree yet). The new tree's id, or `None` when it is left empty, as
/// git does not keep empty directories.
fn edit_tree(
    store: &dyn GitStore,
    id: Option<&ObjectId>,
    path: &[String],
    put: Option<(EntryKind, ObjectId)>,
) -> Result<Option<ObjectId>, Error> {
    let mut tree = match id {
        Some(id) => read_tree(store, id)?,
        None => Tree::empty(),
    };
    let Some((name, rest)) = path.split_first() else {
        return Err(Error::new("a git path is empty"));
    };
    let position = tree.entries.iter().position(|entry| entry.filename == name.as_bytes());
    let replacement = if rest.is_empty() {
        put
    } else {
        let child = match position.map(|index| &tree.entries[index]) {
            Some(entry) if entry.mode.is_tree() => Some(entry.oid),
            Some(_) => return Err(Error::new(format!("found file instead of directory at {name}"))),
            None if put.is_none() => return Ok(id.copied()),
            None => None,
        };
        edit_tree(store, child.as_ref(), rest, put)?.map(|child| (EntryKind::Tree, child))
    };
    match (position, replacement) {
        (Some(index), Some((kind, oid))) => {
            tree.entries[index].mode = kind.into();
            tree.entries[index].oid = oid;
        }
        (Some(index), None) => {
            tree.entries.remove(index);
        }
        (None, Some((kind, oid))) => tree.entries.push(Entry {
            mode: kind.into(),
            filename: BString::from(name.as_str()),
            oid,
        }),
        (None, None) => return Ok(id.copied()),
    }
    if tree.entries.is_empty() {
        return Ok(None);
    }
    tree.entries.sort();
    write_tree(store, &tree).map(Some)
}

/// The tree `root` with `edits` applied; the empty tree when nothing is left.
pub(crate) fn apply_edits(store: &dyn GitStore, root: Option<&ObjectId>, edits: &[Edit]) -> Result<ObjectId, Error> {
    let mut current = root.copied();
    for edit in edits {
        let (Edit::Put(path, ..) | Edit::Remove(path)) = edit;
        if path.len() > MAX_PATH_DEPTH {
            return Err(Error::new(format!(
                "a git path has more than {MAX_PATH_DEPTH} directories"
            )));
        }
        current = match edit {
            Edit::Put(path, kind, id) => edit_tree(store, current.as_ref(), path, Some((*kind, *id)))?,
            Edit::Remove(path) => edit_tree(store, current.as_ref(), path, None)?,
        };
    }
    match current {
        Some(id) => Ok(id),
        None => write_tree(store, &Tree::empty()),
    }
}

/// Commit `edits` on `branch`. `edits` is called with the head commit (or `None` on an empty branch) and answers the
/// changes and the message, or `None` for nothing to commit; it is called again on a fresh head if another writer
/// moves the branch first. The new commit's id, or `None` when there was nothing to commit or the tree is unchanged.
/// The provider commits through [`commit_as`], with the current user as committer.
#[cfg(test)]
pub(crate) fn commit(
    store: &dyn GitStore,
    branch: &str,
    author: &Author,
    edits: impl FnMut(Option<&CommitInfo>) -> Result<Option<(Vec<Edit>, String)>, Error>,
) -> Result<Option<ObjectId>, Error> {
    commit_as(store, branch, author, author, edits, |_, _| Ok(()))
}

/// [`commit`] with a committer apart from the author: a version written by someone else at another time (the author,
/// whose `user_id` is the `Moqui-User-Id` trailer) committed now by the current user. `before_move` is asked once the
/// commit is written and before the branch moves to it, with the branch's head (none for its first commit) and the
/// commit: its error is the outcome, and the branch stays (the gitECA pre events).
pub(crate) fn commit_as(
    store: &dyn GitStore,
    branch: &str,
    author: &Author,
    committer: &Author,
    mut edits: impl FnMut(Option<&CommitInfo>) -> Result<Option<(Vec<Edit>, String)>, Error>,
    mut before_move: impl FnMut(Option<ObjectId>, ObjectId) -> Result<(), Error>,
) -> Result<Option<ObjectId>, Error> {
    let name = branch_ref(branch);
    for _ in 0..COMMIT_ATTEMPTS {
        let head = head(store, branch)?;
        let Some((changes, message)) = edits(head.as_ref())? else {
            return Ok(None);
        };
        let tree = apply_edits(store, head.as_ref().map(|head| &head.tree), &changes)?;
        if head.as_ref().is_some_and(|head| head.tree == tree) {
            return Ok(None);
        }
        let mut message = message.trim_end().to_string();
        message.push('\n');
        if let Some(user_id) = &author.user_id {
            // into the message's trailer block when it ends in one, else as a block of its own
            if trailers(&message).is_empty() {
                message.push('\n');
            }
            message.push_str(USER_TRAILER);
            message.push_str(user_id);
            message.push('\n');
        }
        let commit = gix::objs::Commit {
            tree,
            parents: head.as_ref().map(|head| head.id).into_iter().collect(),
            author: author.signature(),
            committer: committer.signature(),
            encoding: None,
            message: message.into(),
            extra_headers: Vec::new(),
        };
        let mut buf = Vec::with_capacity(256);
        commit
            .write_to(&mut buf)
            .map_err(|err| Error::new(format!("encoding a git commit: {err}")))?;
        let id = store.write(Kind::Commit, &buf)?;
        before_move(head.as_ref().map(|head| head.id), id)?;
        if store.compare_and_set_ref(&name, head.as_ref().map(|head| head.id), id)? {
            return Ok(Some(id));
        }
    }
    Err(Error::new(format!(
        "branch {branch} kept moving; the commit was not made after {COMMIT_ATTEMPTS} attempts"
    )))
}

/// A person and time on a commit or tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Signature {
    pub name: String,
    pub email: String,
    /// Seconds since the epoch.
    pub seconds: i64,
    /// The time zone offset, in seconds east of UTC.
    pub offset: i32,
}

impl Signature {
    fn of(signature: gix::actor::SignatureRef<'_>) -> Self {
        let time = signature.time().unwrap_or_default();
        Self {
            name: signature.name.trim().to_str_lossy().into_owned(),
            email: signature.email.trim().to_str_lossy().into_owned(),
            seconds: time.seconds,
            offset: time.offset,
        }
    }

    fn unknown() -> Self {
        Self {
            name: String::new(),
            email: String::new(),
            seconds: 0,
            offset: 0,
        }
    }
}

/// Everything a commit says, for logs, the commit view and gitECA rules.
#[derive(Clone, Debug)]
pub(crate) struct CommitDetails {
    pub id: ObjectId,
    pub tree: ObjectId,
    pub parents: Vec<ObjectId>,
    pub author: Signature,
    pub committer: Signature,
    pub message: String,
}

impl CommitDetails {
    /// The first line of the message.
    pub(crate) fn summary(&self) -> &str {
        self.message.lines().next().unwrap_or("").trim()
    }

    /// The `Name: value` lines of the message's last paragraph, when every line of it is one (a continuation line
    /// that starts with a space or tab is joined to the one before), as git reads trailers. The subject alone is not a
    /// trailer block.
    pub(crate) fn trailers(&self) -> Vec<(String, String)> {
        trailers(&self.message)
    }
}

/// The trailers of a commit or tag message: see [`CommitDetails::trailers`].
pub(crate) fn trailers(message: &str) -> Vec<(String, String)> {
    let paragraphs: Vec<&str> = message
        .trim()
        .split("\n\n")
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty())
        .collect();
    if paragraphs.len() < 2 {
        return Vec::new();
    }
    let mut found: Vec<(String, String)> = Vec::new();
    for line in paragraphs[paragraphs.len() - 1].lines() {
        if line.starts_with([' ', '\t']) {
            match found.last_mut() {
                Some((_, value)) => {
                    value.push(' ');
                    value.push_str(line.trim());
                    continue;
                }
                None => return Vec::new(),
            }
        }
        let Some((name, value)) = line.split_once(':') else {
            return Vec::new();
        };
        if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
            return Vec::new();
        }
        found.push((name.to_string(), value.trim().to_string()));
    }
    found
}

pub(crate) fn commit_details(store: &dyn GitStore, id: &ObjectId) -> Result<CommitDetails, Error> {
    let data = object(store, id, Kind::Commit)?;
    let commit =
        gix::objs::CommitRef::from_bytes(&data, HASH).map_err(|err| Error::new(format!("git commit {id}: {err}")))?;
    Ok(CommitDetails {
        id: *id,
        tree: commit.tree(),
        parents: if store.is_shallow(id)? {
            Vec::new()
        } else {
            commit.parents().collect()
        },
        author: commit.author().map_or_else(|_| Signature::unknown(), Signature::of),
        committer: commit.committer().map_or_else(|_| Signature::unknown(), Signature::of),
        message: commit.message.to_str_lossy().into_owned(),
    })
}

/// An annotated tag object.
#[derive(Clone, Debug)]
pub(crate) struct TagDetails {
    pub name: String,
    pub target: ObjectId,
    pub target_kind: Kind,
    pub tagger: Option<Signature>,
    pub message: String,
}

pub(crate) fn tag_details(store: &dyn GitStore, id: &ObjectId) -> Result<TagDetails, Error> {
    let data = object(store, id, Kind::Tag)?;
    let tag = gix::objs::TagRef::from_bytes(&data, HASH).map_err(|err| Error::new(format!("git tag {id}: {err}")))?;
    Ok(TagDetails {
        name: tag.name.to_str_lossy().into_owned(),
        target: tag.target(),
        target_kind: tag.target_kind,
        tagger: tag.tagger().ok().flatten().map(Signature::of),
        message: tag.message.to_str_lossy().into_owned(),
    })
}

/// The most commits a revision expression steps back through (`main~N`, each `^` one): each step is a commit read.
pub(crate) const MAX_REVISION_STEPS: u64 = 10_000;

/// A revision as [`parse_revision`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Revision<'a> {
    /// A name or an id with no suffix.
    Plain(&'a str),
    /// A revision, then parent steps: `main~2^2` is `main`, its first parent twice, then that commit's second parent.
    Expression { base: &'a str, steps: Vec<Step> },
    /// Not a revision expression this server reads (`main~x`, `main^{tree}`, `~1` with no revision before it): it names
    /// nothing.
    Malformed,
}

/// One suffix of a revision expression: `times` steps to the `parent`th parent (1 the first); parent 0 (`^0`) is the
/// commit itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Step {
    pub parent: u64,
    pub times: u64,
}

/// `revision` split into the revision it starts from and its `~N`, `^` and `^N` suffixes, as git reads them: `~N` is
/// the first parent N times (`~` once), `^N` the Nth parent (`^` the first, `^0` the commit itself), in any chain
/// (`main~2^2~1`). Git refuses `~` and `^` in a ref name, so a suffix is never part of a branch or tag.
///
/// # Errors
///
/// A refusal (`BadRequest`) when the suffixes step back through more than [`MAX_REVISION_STEPS`] commits.
pub(crate) fn parse_revision(revision: &str) -> Result<Revision<'_>, Error> {
    let Some(at) = revision.find(['~', '^']) else {
        return Ok(Revision::Plain(revision));
    };
    let (base, mut rest) = revision.split_at(at);
    if base.is_empty() {
        return Ok(Revision::Malformed);
    }
    let too_far = || {
        Error::of_kind(
            ErrorKind::BadRequest,
            format!("{revision} steps back through more than {MAX_REVISION_STEPS} commits"),
        )
    };
    let mut steps = Vec::new();
    let mut total = 0u64;
    while let Some(operator) = rest.chars().next() {
        rest = &rest[operator.len_utf8()..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (number, after) = rest.split_at(digits);
        rest = after;
        let number = if number.is_empty() {
            1
        } else {
            number.parse::<u64>().map_err(|_| too_far())?
        };
        let step = match operator {
            '~' => Step {
                parent: 1,
                times: number,
            },
            '^' => Step {
                parent: number,
                times: 1,
            },
            _ => return Ok(Revision::Malformed),
        };
        if step.parent > 0 {
            total = total.saturating_add(step.times);
            if total > MAX_REVISION_STEPS {
                return Err(too_far());
            }
        }
        steps.push(step);
    }
    Ok(Revision::Expression { base, steps })
}

/// The commit `steps` lead to from the commit `start`. `None` when a parent they name is not there: past a root
/// commit, a second parent of a commit with one, or a parent the store does not hold (a shallow mirror's).
pub(crate) fn walk_steps(store: &dyn GitStore, start: ObjectId, steps: &[Step]) -> Result<Option<ObjectId>, Error> {
    let mut current = start;
    for step in steps.iter().filter(|step| step.parent > 0) {
        let index = usize::try_from(step.parent - 1).unwrap_or(usize::MAX);
        for _ in 0..step.times {
            let Some((Kind::Commit, data)) = store.find(&current)? else {
                return Ok(None);
            };
            match commit_of(store, &current, &data)?.parents.get(index) {
                Some(parent) => current = *parent,
                None => return Ok(None),
            }
        }
    }
    Ok(store.object_size(&current)?.map(|_| current))
}

/// The object `revision` names in a repository whose default branch is `branch`: empty or `HEAD` for that branch's
/// head, a full ref name, a branch or tag name, a full object id, or a unique prefix of at least 4 hex digits; any of
/// these with `~N`, `^` and `^N` suffixes ([`parse_revision`]) names the commit they step to from the commit it names.
/// `None` when it names nothing; an ambiguous prefix, or suffixes that step back too far, is a refusal.
pub(crate) fn resolve_revision(store: &dyn GitStore, branch: &str, revision: &str) -> Result<Option<ObjectId>, Error> {
    match parse_revision(revision.trim())? {
        Revision::Plain(name) => resolve_name(store, branch, name),
        Revision::Malformed => Ok(None),
        Revision::Expression { base, steps } => match resolve_name(store, branch, base)? {
            Some(id) => match super::revwalk::peel_to_commit(store, &id)? {
                Some(commit) => walk_steps(store, commit, &steps),
                None => Ok(None),
            },
            None => Ok(None),
        },
    }
}

/// The object a revision with no suffix names ([`resolve_revision`]).
fn resolve_name(store: &dyn GitStore, branch: &str, revision: &str) -> Result<Option<ObjectId>, Error> {
    if revision.is_empty() || revision == "HEAD" {
        return store.read_ref(&branch_ref(branch));
    }
    if revision.len() == 40 {
        if let Ok(id) = ObjectId::from_hex(revision.as_bytes()) {
            return Ok(store.object_size(&id)?.map(|_| id));
        }
    }
    let names = if revision.starts_with("refs/") {
        vec![revision.to_string()]
    } else {
        vec![branch_ref(revision), format!("refs/tags/{revision}")]
    };
    for name in names {
        if let Some(id) = store.read_ref(&name)? {
            return Ok(Some(id));
        }
    }
    let found = store.find_prefix(revision, 2)?;
    match found.as_slice() {
        [] => Ok(None),
        [id] => Ok(Some(*id)),
        _ => Err(Error::of_kind(
            ErrorKind::BadRequest,
            format!("{revision} names more than one object; give more digits"),
        )),
    }
}

/// The `Moqui-User-Id` trailer of a commit message.
pub(crate) fn user_of(message: &str) -> Option<String> {
    message
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix(USER_TRAILER))
        .map(|user| user.trim().to_string())
        .filter(|user| !user.is_empty())
}

/// A commit message without its `Moqui-User-Id` trailer: the note of the version it made. `None` when nothing is left.
pub(crate) fn note_of(message: &str) -> Option<String> {
    let kept: Vec<&str> = message.lines().filter(|line| !line.starts_with(USER_TRAILER)).collect();
    let note = kept.join("\n").trim().to_string();
    (!note.is_empty()).then_some(note)
}

pub(crate) fn version_date(seconds: i64) -> Value {
    jiff::Timestamp::from_second(seconds).map_or(Value::Null, Value::Timestamp)
}

/// The bytes of the file at `path` in commit `commit`, or `None` when it is not a file there.
pub(crate) fn read_at(store: &dyn GitStore, commit: &ObjectId, path: &[String]) -> Result<Option<Vec<u8>>, Error> {
    let commit = read_commit(store, commit)?;
    match resolve(store, &commit.tree, path)? {
        Some((mode, blob)) if !mode.is_tree() => object(store, &blob, Kind::Blob).map(Some),
        _ => Ok(None),
    }
}

#[cfg(test)]
#[path = "ops_tests.rs"]
mod tests;
