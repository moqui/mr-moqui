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

//! The files under a location, a page at a time: `ec.resource.walkChanges`, by which a library is scanned however many
//! files are in it. Guide: `docs/data/Revision-Management.md`, "Walking a tree".
//!
//! **Order.** A folder's files come first, by name, and then its folders, by name, each with everything under it before
//! the next one. Names are in the order of their UTF-8 bytes ([`walk_order`]).
//!
//! **Cursor.** [`WalkPage::after`] is a place in that order: `a/b/c.jpg` goes on after that file, and `a/b/` with the
//! folder `a/b`. It holds no state of a server, so another process, or this one days later, goes on from it: files put
//! before the place meanwhile are missed until the next walk, and those after it are found. Only a page with no `after`
//! ends the walk. A page may be short, or have no file at all, and still name a place, as each also
//! ends by time.
//!
//! **What a finished walk says.** Each file that was at its path from the first page to the last was given, or is under a
//! path of [`WalkPage::problems`]. A file that was not given may still be there: one that was moved meanwhile, itself or
//! with a folder above it, from after the place to before it. So a caller asks for such a file before it takes it for gone.
//!
//! **Memory.** Of a folder only the names of one page are held, the smallest after the cursor, so a folder is read again
//! for each page of it; of its folders [`FOLDERS_AT_ONCE`].

use std::cmp::Ordering;
use std::collections::{BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use crate::context::{Error, ErrorKind};

/// The files of a page when the caller names no number.
pub const DEFAULT_LIMIT: usize = 500;

/// The most files of a page.
pub const MAX_LIMIT: usize = 5_000;

/// How long a page goes on to the next folder or group of files.
const PAGE_TIME: Duration = Duration::from_secs(5);

/// The names of folders held of one folder; past them it is read again.
const FOLDERS_AT_ONCE: usize = 10_000;

/// The files looked at between two looks at the clock.
const DESCRIBED_AT_ONCE: usize = 200;

/// The problems after which a page ends at the next folder, and the most names of one folder told as problems.
const MAX_PROBLEMS: usize = 100;

/// The deepest folder that is read.
const MAX_DEPTH: usize = 128;

/// What a page is asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WalkRequest {
    /// Where to go on: the `after` of the page before; `None` to begin.
    pub after: Option<String>,
    /// The most files, [`DEFAULT_LIMIT`] and at most [`MAX_LIMIT`].
    pub limit: Option<usize>,
    /// On storage whose tree has versions (`git://`): only what changed since this one.
    pub since_version: Option<String>,
}

impl WalkRequest {
    /// The most files of the page.
    #[must_use]
    pub fn page_size(&self) -> usize {
        self.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
    }
}

/// One file of a page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WalkedFile {
    /// From the location that is walked.
    pub path: String,
    pub size: Option<u64>,
    /// Of its last change, in milliseconds; `None` when the storage does not know it now.
    pub date: Option<i64>,
    pub version_name: Option<String>,
    /// Its [`crate::context::ContentAddress::tag`]: another tag is another content.
    pub tag: Option<String>,
    /// It was there at the version asked about and is no more.
    pub is_deleted: bool,
}

/// What a walk could not give. The files it is about may still be there, so nothing is to be taken for deleted by it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalkProblem {
    pub path: String,
    pub is_folder: bool,
    pub reason: String,
}

/// One page of a walk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WalkPage {
    pub files: Vec<WalkedFile>,
    pub problems: Vec<WalkProblem>,
    /// Where the next page goes on; `None` when the walk is at its end.
    pub after: Option<String>,
    /// The version of the whole tree that is walked, where it has one: what to ask about the next time.
    pub version_name: Option<String>,
    /// The files are all of the tree's, so what is not among those of all its pages is not there. False when they are the
    /// changes since a version.
    pub is_whole_tree: bool,
    /// The changes since that version cannot be told, or the version the cursor is of is no longer there: no files are
    /// given, and the caller begins a walk of the whole tree.
    pub whole_tree_needed: bool,
}

impl WalkPage {
    /// The answer that the whole tree is to be walked.
    #[must_use]
    pub fn whole_tree_needed(version_name: Option<String>) -> Self {
        Self {
            version_name,
            whole_tree_needed: true,
            ..Self::default()
        }
    }
}

/// The smallest names after a given one, at most so many.
struct Smallest<'a> {
    after: Option<&'a str>,
    limit: usize,
    held: BTreeSet<String>,
    /// There are names past those held.
    more: bool,
}

impl<'a> Smallest<'a> {
    fn new(after: Option<&'a str>, limit: usize) -> Self {
        Self {
            after,
            limit,
            held: BTreeSet::new(),
            more: false,
        }
    }

    fn add(&mut self, name: &str) {
        if self.after.is_some_and(|after| name <= after) || self.held.contains(name) {
            return;
        }
        if self.held.len() >= self.limit {
            self.more = true;
            if self.held.last().is_none_or(|last| name >= last.as_str()) {
                return;
            }
            self.held.pop_last();
        }
        self.held.insert(name.to_string());
    }
}

/// A folder being read: the storage gives it each name, in any order, and it keeps those the page is for.
pub struct FolderRead<'a> {
    path: &'a str,
    files: Smallest<'a>,
    folders: Smallest<'a>,
    /// It is read for the first time in this walk, so its names that cannot be given are told.
    first: bool,
    problems: Vec<WalkProblem>,
    untold: usize,
}

impl FolderRead<'_> {
    /// The folder, from the location that is walked; empty for that one.
    #[must_use]
    pub fn path(&self) -> &str {
        self.path
    }

    /// A file or folder of it. One whose name starts with a dot is hidden and left out.
    pub fn name(&mut self, name: &str, is_file: bool) {
        if name.starts_with('.') {
            return;
        }
        if name.contains('#') {
            self.unsayable(
                name,
                is_file,
                "a name with # in it is not read, as no location can say it",
            );
            return;
        }
        if is_file {
            self.files.add(name);
        } else {
            self.folders.add(name);
        }
    }

    /// A name that no location can say, as `shown`.
    pub fn unsayable(&mut self, shown: &str, is_file: bool, reason: &str) {
        if !self.first || shown.starts_with('.') {
            return;
        }
        if self.problems.len() >= MAX_PROBLEMS {
            self.untold += 1;
            return;
        }
        self.problems.push(WalkProblem {
            path: below(self.path, shown),
            is_folder: !is_file,
            reason: reason.to_string(),
        });
    }

    fn told(&mut self) -> Vec<WalkProblem> {
        let mut problems = std::mem::take(&mut self.problems);
        if self.untold > 0 {
            problems.push(WalkProblem {
                path: self.path.to_string(),
                is_folder: true,
                reason: format!("{} more names that are not read", self.untold),
            });
        }
        problems
    }
}

/// A storage that can be walked.
pub trait WalkSource {
    /// Give `read` each name of its folder; false when there is no such folder.
    ///
    /// # Errors
    ///
    /// When the folder cannot be read: of [`ErrorKind::Unavailable`] when nothing of the storage can, which ends the walk.
    /// Any other is told as a problem of that folder, and the walk goes on beside it.
    fn read_folder(&mut self, read: &mut FolderRead<'_>) -> Result<bool, Error>;

    /// The files `names` of `folder`, in their order. One that is no longer there is left out; when it is the folder that is
    /// not, that is a problem ([`gone`]).
    ///
    /// # Errors
    ///
    /// When the storage cannot be read. A single file that cannot is a problem to `problems`.
    fn describe(
        &mut self,
        folder: &str,
        names: &[String],
        problems: &mut Vec<WalkProblem>,
    ) -> Result<Vec<WalkedFile>, Error>;
}

/// The path of `name` in `folder`.
#[must_use]
pub fn below(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_string()
    } else {
        format!("{folder}/{name}")
    }
}

/// The order in which a walk gives two files, by their paths. A path that ends with `/` stands before everything in that
/// folder.
#[must_use]
pub fn walk_order(left: &str, right: &str) -> Ordering {
    let (mut left, mut right) = (left, right);
    loop {
        match (left.split_once('/'), right.split_once('/')) {
            (None, None) => return left.cmp(right),
            // the files of a folder are before its folders
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some((left_name, left_rest)), Some((right_name, right_rest))) => match left_name.cmp(right_name) {
                Ordering::Equal => (left, right) = (left_rest, right_rest),
                order => return order,
            },
        }
    }
}

/// A folder whose files were given, with its folders that are still to come.
struct Frame {
    path: String,
    folders: VecDeque<String>,
    more: bool,
    /// The last of its folders that was begun.
    last: Option<String>,
}

/// The folders above a cursor's place, the folder it is in, and the last file given of that one.
fn place_of(after: &str) -> Result<(Vec<Frame>, String, Option<String>), Error> {
    let refused = || Error::of_kind(ErrorKind::BadRequest, format!("no walk goes on after {after:?}"));
    let (folder, file) = after.rsplit_once('/').unwrap_or(("", after));
    let mut frames = Vec::new();
    let mut path = String::new();
    for part in folder.split('/').filter(|_| !folder.is_empty()) {
        if matches!(part, "" | "." | "..") {
            return Err(refused());
        }
        let next = below(&path, part);
        frames.push(Frame {
            path,
            folders: VecDeque::new(),
            more: true,
            last: Some(part.to_string()),
        });
        path = next;
    }
    if after.starts_with('/') || matches!(file, "." | "..") {
        return Err(refused());
    }
    Ok((frames, path, (!file.is_empty()).then(|| file.to_string())))
}

/// One page of the whole tree of `source`.
///
/// # Errors
///
/// When the folder that is walked is not there ([`ErrorKind::NotFound`]) or cannot be read, when its storage is not here
/// ([`ErrorKind::Unavailable`]), and for an `after` no walk gave.
pub fn walk_tree(source: &mut dyn WalkSource, request: &WalkRequest) -> Result<WalkPage, Error> {
    walk_until(source, request, Instant::now() + PAGE_TIME)
}

fn walk_until(source: &mut dyn WalkSource, request: &WalkRequest, until: Instant) -> Result<WalkPage, Error> {
    let limit = request.page_size();
    let mut page = WalkPage {
        is_whole_tree: true,
        ..WalkPage::default()
    };
    let (mut frames, mut folder, mut after) = place_of(request.after.as_deref().unwrap_or_default())?;
    // a folder that was listed, or that the cursor names, and is not there when it is read is a problem of the page, and
    // the folder that is walked an error; a source whose storage can be taken away looks itself, at each read, whether it
    // is still the one the walk began in, as an empty folder is what a disk leaves behind
    loop {
        loop {
            let first = after.is_none();
            let room = limit - page.files.len();
            let folders = if first { FOLDERS_AT_ONCE } else { 0 };
            let Some(names) = read(source, &mut page, &folder, after.as_deref(), room, None, folders)? else {
                break;
            };
            let mut described = 0;
            for chunk in names.files.chunks(DESCRIBED_AT_ONCE) {
                page.files.extend(source.describe(&folder, chunk, &mut page.problems)?);
                described += chunk.len();
                if described < names.files.len() && Instant::now() >= until {
                    page.after = chunk.last().map(|name| below(&folder, name));
                    return Ok(page);
                }
            }
            if let (true, Some(last)) = (names.more_files, names.files.last()) {
                if page.files.len() >= limit || Instant::now() >= until {
                    page.after = Some(below(&folder, last));
                    return Ok(page);
                }
                // some were gone when they were looked at, so there is room for more of this folder
                after = Some(last.clone());
                continue;
            }
            // read from the middle of its files, its folders were not kept
            frames.push(Frame {
                path: folder.clone(),
                more: !first || names.more_folders,
                folders: names.folders,
                last: None,
            });
            break;
        }
        let Some(next) = next_folder(source, &mut page, &mut frames)? else {
            return Ok(page);
        };
        folder = next;
        after = None;
        if page.files.len() >= limit || page.problems.len() >= MAX_PROBLEMS || Instant::now() >= until {
            page.after = Some(format!("{folder}/"));
            return Ok(page);
        }
    }
}

/// The folder that comes next, `None` at the end of the walk.
fn next_folder(
    source: &mut dyn WalkSource,
    page: &mut WalkPage,
    frames: &mut Vec<Frame>,
) -> Result<Option<String>, Error> {
    loop {
        let depth = frames.len();
        let Some(frame) = frames.last_mut() else {
            return Ok(None);
        };
        if frame.folders.is_empty() && frame.more {
            let found = read(
                source,
                page,
                &frame.path,
                None,
                0,
                frame.last.as_deref(),
                FOLDERS_AT_ONCE,
            )?;
            (frame.folders, frame.more) =
                found.map_or_else(Default::default, |found| (found.folders, found.more_folders));
        }
        let Some(name) = frame.folders.pop_front() else {
            frames.pop();
            continue;
        };
        let path = below(&frame.path, &name);
        frame.last = Some(name);
        if depth >= MAX_DEPTH {
            page.problems.push(WalkProblem {
                path,
                is_folder: true,
                reason: "it is too deep to be read".to_string(),
            });
            continue;
        }
        return Ok(Some(path));
    }
}

/// What a page says of the folder `path` that was there when it was listed, or when the cursor in it was made.
#[must_use]
pub fn gone(path: &str) -> WalkProblem {
    WalkProblem {
        path: path.to_string(),
        is_folder: true,
        reason: "the folder is no longer there".to_string(),
    }
}

struct Names {
    files: Vec<String>,
    more_files: bool,
    folders: VecDeque<String>,
    more_folders: bool,
}

/// Names of a folder; `None` when it is not there or cannot be read, which is a problem of the page. For the
/// folder that is walked both are errors.
fn read(
    source: &mut dyn WalkSource,
    page: &mut WalkPage,
    path: &str,
    files_after: Option<&str>,
    files: usize,
    folders_after: Option<&str>,
    folders: usize,
) -> Result<Option<Names>, Error> {
    let mut read = FolderRead {
        path,
        files: Smallest::new(files_after, files),
        folders: Smallest::new(folders_after, folders),
        first: files_after.is_none() && folders_after.is_none() && files > 0,
        problems: Vec::new(),
        untold: 0,
    };
    match source.read_folder(&mut read) {
        Ok(true) => {}
        Ok(false) if path.is_empty() => {
            return Err(Error::of_kind(ErrorKind::NotFound, "there is no such folder to walk"));
        }
        Ok(false) => {
            page.problems.push(gone(path));
            return Ok(None);
        }
        Err(err) if path.is_empty() || err.kind() == ErrorKind::Unavailable => return Err(err),
        Err(err) => {
            page.problems.push(WalkProblem {
                path: path.to_string(),
                is_folder: true,
                reason: err.message().to_string(),
            });
            return Ok(None);
        }
    }
    page.problems.extend(read.told());
    Ok(Some(Names {
        more_files: read.files.more,
        files: read.files.held.into_iter().collect(),
        more_folders: read.folders.more,
        folders: read.folders.held.into_iter().collect(),
    }))
}

#[cfg(test)]
#[path = "walk_tests.rs"]
mod tests;
