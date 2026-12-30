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

//! A bare repository on disk, through gitoxide: the `local` kind (written to) and the `remote` kind (a mirror that
//! only fetch changes). Every gix call for a repository on disk is in this file.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use gix::objs::{Find as _, Kind, Write as _};
use gix::refs::transaction::{PreviousValue, RefEdit as GixRefEdit};
use gix::refs::{FullName, Target};
use gix::ObjectId;

use super::durable;
use super::store::{is_hex_prefix, ref_changes, GitStore, RefChange, RefEdit, RefOutcome};
use moqui_core::context::{Error, ErrorKind};
use moqui_lib::remote_url::{RemoteScheme, RemoteUrl};

fn git_error(what: &str, path: &Path, err: impl std::fmt::Display) -> Error {
    Error::new(format!("{what} {}: {err}", path.display()))
}

/// What tells a directory from another that has its name later: where a disk is taken away an empty folder is left, or
/// none.
#[derive(Clone, Copy, Debug)]
struct Place {
    device: u64,
    inode: u64,
    /// Some file systems number a directory anew while it is in use, and others give a number again at once, so the
    /// time it was made says more where it is known.
    made: Option<std::time::SystemTime>,
}

impl Place {
    /// The directory at `path`; `None` when nothing is there, or it cannot be looked at.
    fn of(path: &Path) -> Option<Self> {
        let found = std::fs::metadata(path).ok().filter(std::fs::Metadata::is_dir)?;
        #[cfg(unix)]
        let (device, inode) = {
            use std::os::unix::fs::MetadataExt as _;
            (found.dev(), found.ino())
        };
        #[cfg(not(unix))]
        let (device, inode) = (0, 0);
        Some(Self {
            device,
            inode,
            made: found.created().ok(),
        })
    }

    fn is(self, other: Self) -> bool {
        self.device == other.device
            && match (self.made, other.made) {
                (Some(made), Some(other)) => made == other,
                _ => self.inode == other.inode,
            }
    }
}

/// The objects directories that `objects/info/alternates` of the repository at `path` names, each with its place.
fn borrowed(path: &Path) -> Vec<(PathBuf, Option<Place>)> {
    let objects = path.join("objects");
    std::fs::read_to_string(objects.join("info").join("alternates"))
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| objects.join(line))
        .map(|from| (from.clone(), Place::of(&from)))
        .collect()
}

/// A bare repository directory. `gix::ThreadSafeRepository` is shared; each call makes a thread-local handle.
///
/// gix answers "none" for a directory that is no longer there. So that a disk that goes away under an open repository
/// does not read as an empty one, each answer that something is not there is given only while the directory is the one
/// that was opened ([`GitStore::still_there`]), and nothing is written otherwise.
#[derive(Debug)]
pub(crate) struct FsStore {
    path: PathBuf,
    /// As it was opened.
    place: Option<Place>,
    /// Where it reads objects of others: a fork its parent's.
    borrowed: Vec<(PathBuf, Option<Place>)>,
    repo: gix::ThreadSafeRepository,
}

impl FsStore {
    /// Open the bare repository at `path`.
    pub(crate) fn open(path: &Path) -> Result<Self, Error> {
        let place = Place::of(path);
        let borrowed = borrowed(path);
        let repo =
            gix::ThreadSafeRepository::open(path).map_err(|err| git_error("cannot open git repository", path, err))?;
        Ok(Self {
            path: path.to_path_buf(),
            place,
            borrowed,
            repo,
        })
    }

    /// Whether a directory it reads objects from was not there when it was opened.
    pub(crate) fn lacks_borrowed(&self) -> bool {
        self.borrowed.iter().any(|(_, place)| place.is_none())
    }

    /// `answer`, which says that something is not there: true only while the directory is.
    fn none<T>(&self, answer: T) -> Result<T, Error> {
        self.still_there().map(|()| answer)
    }

    /// Create a bare repository at `path` whose `HEAD` names `branch`, or open the one already there.
    pub(crate) fn init(path: &Path, branch: &str) -> Result<Self, Error> {
        if path.join("HEAD").is_file() {
            return Self::open(path);
        }
        // the directories made for it, up to one that was there
        let above: Vec<&Path> = path.ancestors().skip(1).take_while(|dir| !dir.exists()).collect();
        let parent = above.last().map_or(path, |dir| *dir).parent();
        std::fs::create_dir_all(path).map_err(|err| git_error("cannot create", path, err))?;
        gix::init_bare(path).map_err(|err| git_error("cannot create git repository", path, err))?;
        set_head(path, branch)?;
        durable::files(
            path,
            &["config", "objects/pack", "refs/heads", "refs/tags"].map(|name| path.join(name)),
        )?;
        above.into_iter().chain(parent).try_for_each(durable::names)?;
        Self::open(path)
    }

    /// How many refs there are, each read.
    ///
    /// # Errors
    ///
    /// One cannot be read: [`GitStore::list_refs`] passes it over, which a collection may not.
    pub(crate) fn readable_refs(&self) -> Result<usize, Error> {
        let what = "cannot read the refs of";
        let repo = self.local();
        let platform = repo.references().map_err(|err| git_error(what, &self.path, err))?;
        let mut count = 0;
        for reference in platform.all().map_err(|err| git_error(what, &self.path, err))? {
            if let Err(err) = reference {
                return Err(Error::new(format!(
                    "a ref in {} cannot be read: {err}",
                    self.path.display()
                )));
            }
            count += 1;
        }
        self.none(count)
    }

    fn local(&self) -> gix::Repository {
        self.repo.to_thread_local()
    }

    /// Where the history was cut, when it was.
    fn shallow(&self) -> Result<Option<gix::shallow::Commits>, Error> {
        self.local()
            .shallow_commits()
            .map_err(|err| git_error("cannot read the shallow file of", &self.path, err))
    }

    /// One transaction for `edits`: all are made, or none when a ref moved or could not be locked. An error with `true` is
    /// one that came while they were made, when some may be. What a ref is to hold is on the disk before it has the ref's
    /// name, as git has it: between gix's two steps, which its `edit_references` makes in one.
    fn edit(&self, edits: &[&RefEdit]) -> Result<(), (Error, bool)> {
        let failed = |err: gix::Error| git_error("cannot update refs of", &self.path, err);
        let repo = self.local();
        // git's own settings and defaults
        let wait = |key: &str, default: u64| match repo.config_snapshot().integer(key) {
            Some(0) => gix::lock::acquire::Fail::Immediately,
            millis => gix::lock::acquire::Fail::AfterDurationWithBackoff(Duration::from_millis(
                millis.map_or(default, |millis| u64::try_from(millis).unwrap_or(u64::MAX)),
            )),
        };
        let committer = repo.committer().transpose().map_err(|err| (failed(err), false))?;
        let prepared = repo
            .refs
            .transaction()
            .prepare(
                Self::changes(edits).map_err(|err| (err, false))?,
                wait("core.filesRefLockTimeout", 100),
                wait("core.packedRefsTimeout", 1000),
            )
            .map_err(|err| (failed(err), false))?;
        let locks: Vec<PathBuf> = edits
            .iter()
            .filter(|edit| edit.new.is_some() && !edit.name.starts_with(INCOMING))
            .map(|edit| self.path.join(format!("{}.lock", edit.name)))
            .collect();
        durable::bytes(&self.path, &locks).map_err(|err| (err, false))?;
        #[cfg(test)]
        durable::tests::note(durable::tests::What::Refs, &self.path);
        prepared
            .commit(committer)
            .map(|_| ())
            .map_err(|err| (failed(err), true))
    }

    fn changes(edits: &[&RefEdit]) -> Result<Vec<GixRefEdit>, Error> {
        let mut changes = Vec::with_capacity(edits.len());
        for edit in edits {
            let name = FullName::try_from(edit.name.as_str())
                .map_err(|err| Error::new(format!("bad ref name {}: {err}", edit.name)))?;
            let expected = match edit.expected {
                Some(previous) => PreviousValue::MustExistAndMatch(Target::Object(previous)),
                None => PreviousValue::MustNotExist,
            };
            changes.push(match edit.new {
                Some(new) => GixRefEdit::update(name, new, expected, "moqui"),
                None => GixRefEdit::delete(name, expected),
            });
        }
        Ok(changes)
    }
}

/// A repository on the disk is not written from what only reads, nor in a sim, whose copy it is not part of.
fn not_fenced() -> Result<(), Error> {
    moqui_core::entity::fence::check_effect(
        moqui_core::entity::fence::Effect::Resource,
        "a git repository on the disk",
    )?;
    Ok(())
}

/// Point `HEAD` of a bare repository at `branch`, so `git clone` of it checks that branch out.
pub(crate) fn set_head(path: &Path, branch: &str) -> Result<(), Error> {
    not_fenced()?;
    durable::replace(&path.join("HEAD"), format!("ref: refs/heads/{branch}\n").as_bytes())
}

/// Content that is an error when it has more or fewer bytes than were said.
struct Exact<'a> {
    input: &'a mut dyn std::io::Read,
    left: u64,
}

impl std::io::Read for Exact<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let count = self.input.read(buf)?;
        if count == 0 && self.left > 0 && !buf.is_empty() {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        self.left = self
            .left
            .checked_sub(count as u64)
            .ok_or_else(|| std::io::Error::other("more content than was said"))?;
        Ok(count)
    }
}

impl GitStore for FsStore {
    fn find(&self, id: &ObjectId) -> Result<Option<(Kind, Vec<u8>)>, Error> {
        let repo = self.local();
        let mut buf = Vec::new();
        match repo.objects.try_find(id, &mut buf) {
            Ok(Some(data)) => {
                let kind = data.kind;
                Ok(Some((kind, buf)))
            }
            Ok(None) => self.none(None),
            Err(err) => Err(git_error(&format!("cannot read object {id} of"), &self.path, err)),
        }
    }

    fn still_there(&self) -> Result<(), Error> {
        let same = |path: &Path, place: Option<Place>| match (place, Place::of(path)) {
            (Some(opened), Some(now)) => opened.is(now),
            (opened, now) => opened.is_none() && now.is_none(),
        };
        let gone = if same(&self.path, self.place) && self.path.join("HEAD").is_file() {
            self.borrowed
                .iter()
                .find(|(path, place)| !same(path, *place))
                .map(|(path, _)| path)
        } else {
            Some(&self.path)
        };
        let Some(gone) = gone else { return Ok(()) };
        tracing::warn!(
            "{} is not the directory that was opened: is the disk mounted?",
            gone.display()
        );
        Err(Error::of_kind(
            ErrorKind::Unavailable,
            "the repository's directory on the server's disk went away while it was in use (see Git-Hosting, When a \
             disk is not there)",
        ))
    }

    /// Read from the `shallow` file, which gix reads again when it has changed. Asked of each commit of a walk, so it
    /// does not look at the directory: the parents that a commit then has are looked up.
    fn is_shallow(&self, id: &ObjectId) -> Result<bool, Error> {
        Ok(self
            .shallow()?
            .is_some_and(|commits| commits.iter().any(|commit| commit == id)))
    }

    fn shallow_commits(&self) -> Result<Vec<ObjectId>, Error> {
        match self.shallow()? {
            Some(commits) => Ok(commits.iter().copied().collect()),
            None => self.none(Vec::new()),
        }
    }

    fn object_size(&self, id: &ObjectId) -> Result<Option<u64>, Error> {
        match self.local().try_find_header(*id) {
            Ok(Some(header)) => Ok(Some(header.size())),
            Ok(None) => self.none(None),
            Err(err) => Err(git_error(&format!("cannot read object {id} of"), &self.path, err)),
        }
    }

    fn find_prefix(&self, prefix: &str, limit: usize) -> Result<Vec<ObjectId>, Error> {
        if !is_hex_prefix(prefix) {
            return Ok(Vec::new());
        }
        let prefix = gix::hash::Prefix::from_hex(prefix)
            .map_err(|err| Error::new(format!("bad object id prefix {prefix}: {err}")))?;
        let mut candidates = HashSet::new();
        self.local()
            .objects
            .lookup_prefix(prefix, Some(&mut candidates))
            .map_err(|err| git_error("cannot look up objects of", &self.path, err))?;
        let mut found: Vec<ObjectId> = candidates.into_iter().collect();
        found.sort();
        found.truncate(limit);
        if found.is_empty() {
            return self.none(found);
        }
        Ok(found)
    }

    fn write(&self, kind: Kind, data: &[u8]) -> Result<ObjectId, Error> {
        not_fenced()?;
        self.still_there()?;
        let id = self
            .local()
            .objects
            .write_buf(kind, data)
            .map_err(|err| git_error("cannot write an object to", &self.path, err))?;
        durable::written(&self.path, id)?;
        Ok(id)
    }

    /// Deflated into its file as it is read, never all in memory.
    fn write_stream(&self, kind: Kind, size: u64, input: &mut dyn std::io::Read) -> Result<ObjectId, Error> {
        not_fenced()?;
        self.still_there()?;
        // the object's header says its size, so it is refused before it has a name when the content is of another
        let mut exact = Exact { input, left: size };
        let id = self
            .local()
            .objects
            .write_stream(kind, size, &mut exact)
            .map_err(|err| git_error("cannot write an object to", &self.path, err))?;
        durable::written(&self.path, id)?;
        Ok(id)
    }

    fn read_ref(&self, name: &str) -> Result<Option<ObjectId>, Error> {
        let repo = self.local();
        let found = repo
            .try_find_reference(name)
            .map_err(|err| git_error(&format!("cannot read ref {name} of"), &self.path, err))?;
        match found {
            Some(mut reference) => reference
                .peel_to_id()
                .map(|id| Some(id.detach()))
                .map_err(|err| git_error(&format!("cannot read ref {name} of"), &self.path, err)),
            None => self.none(None),
        }
    }

    fn disk_path(&self) -> Option<&Path> {
        Some(&self.path)
    }

    /// The handle keeps packs mapped while a pack is written from them, and ignores replace refs, as gix's pack
    /// generator requires.
    fn pack_handle(&self) -> Option<gix::odb::store::Handle<std::sync::Arc<gix::odb::Store>>> {
        let mut handle = self.repo.objects.to_handle_arc();
        handle.prevent_pack_unload();
        handle.ignore_replacements = true;
        Some(handle)
    }

    fn list_refs(&self, prefix: &str) -> Result<Vec<(String, ObjectId)>, Error> {
        let repo = self.local();
        let platform = repo
            .references()
            .map_err(|err| git_error("cannot list refs of", &self.path, err))?;
        let mut refs = Vec::new();
        for reference in platform
            .all()
            .map_err(|err| git_error("cannot list refs of", &self.path, err))?
        {
            let reference = match reference {
                Ok(reference) => reference,
                Err(err) => {
                    tracing::error!("an unreadable ref in {}: {err}", self.path.display());
                    continue;
                }
            };
            let name = reference.name().as_bstr().to_string();
            if !name.starts_with(prefix) {
                continue;
            }
            if let Some(id) = reference.target().try_id() {
                refs.push((name, id.to_owned()));
            }
        }
        refs.sort();
        // a listing that a disk going away cut short has some of them
        self.none(refs)
    }

    fn refs_are_readable(&self) -> Result<(), Error> {
        self.readable_refs().map(|_| ())
    }

    /// An atomic update is one gix transaction (every ref locked, then all written); otherwise each edit is its own.
    /// A failed transaction is stale when a ref no longer points where its edit expects; anything else is an error. The
    /// refs moved are on the disk when it returns, after the objects written for them ([`durable`]).
    fn update_refs(&self, edits: &[RefEdit], atomic: bool) -> Result<Vec<RefOutcome>, Error> {
        not_fenced()?;
        self.still_there()?;
        durable::objects(&self.path)?;
        let groups: Vec<Vec<usize>> = if atomic {
            vec![(0..edits.len()).collect()]
        } else {
            (0..edits.len()).map(|index| vec![index]).collect()
        };
        let mut outcomes = vec![RefOutcome::Aborted; edits.len()];
        // many are one transaction where they can be, so that they are forced at once, and each its own where one cannot
        let mut groups = groups;
        if !atomic && edits.len() > durable::MANY {
            match self.edit(&edits.iter().collect::<Vec<_>>()) {
                Ok(()) => {
                    outcomes.fill(RefOutcome::Updated);
                    groups.clear();
                }
                // those that were made are not made again
                Err((_, true)) => {
                    for (edit, outcome) in edits.iter().zip(&mut outcomes) {
                        if self.read_ref(&edit.name)? == edit.new {
                            *outcome = RefOutcome::Updated;
                        }
                    }
                    groups.retain(|group| outcomes[group[0]] != RefOutcome::Updated);
                }
                Err((_, false)) => {}
            }
        }
        for group in groups {
            let members: Vec<&RefEdit> = group.iter().map(|index| &edits[*index]).collect();
            match self.edit(&members) {
                Ok(()) => {
                    for index in &group {
                        outcomes[*index] = RefOutcome::Updated;
                    }
                }
                Err((err, _)) => {
                    let mut any_stale = false;
                    for index in &group {
                        let stale = self.read_ref(&edits[*index].name)? != edits[*index].expected;
                        any_stale |= stale;
                        outcomes[*index] = if stale { RefOutcome::Stale } else { RefOutcome::Aborted };
                    }
                    if !any_stale {
                        return Err(err);
                    }
                }
            }
        }
        // what a fetch cut short leaves of its own refs is cleared by the next
        let moved: Vec<&RefEdit> = edits
            .iter()
            .zip(&outcomes)
            .filter(|(edit, outcome)| **outcome == RefOutcome::Updated && !edit.name.starts_with(INCOMING))
            .map(|(edit, _)| edit)
            .collect();
        if moved.iter().any(|edit| edit.new.is_none()) {
            // a ref that was packed is deleted there, which gix writes and moves in one step
            durable::file(&self.path.join("packed-refs"))?;
        }
        let names: Vec<PathBuf> = moved.iter().map(|edit| self.path.join(&edit.name)).collect();
        durable::places(&self.path, &names)?;
        self.none(outcomes)
    }
}

thread_local! {
    /// Whether this thread's fetches connect only to public addresses ([`deny_internal`]).
    static DENY_INTERNAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While it lives, a fetch on this thread connects only to a public address of the remote's host, the address it
/// checks (SEC-TLS-08): over https the client's resolver refuses a host with any internal address at each connection,
/// a redirect's too, and a redirect to an internal address written out; over ssh the `ssh` command is pinned to an
/// address resolved and checked here, the host's name kept for its known host key. A deploy holds one on a production
/// instance, so a name that resolves to a public address when checked and to an internal one when fetched is refused.
#[must_use = "the fetches deny internal addresses only while it lives"]
pub struct DenyInternal {
    was: bool,
}

impl Drop for DenyInternal {
    fn drop(&mut self) {
        DENY_INTERNAL.with(|deny| deny.set(self.was));
    }
}

/// See [`DenyInternal`].
pub fn deny_internal() -> DenyInternal {
    DenyInternal {
        was: DENY_INTERNAL.with(|deny| deny.replace(true)),
    }
}

/// `command`, the operator's own `ssh` command ([`operator_ssh`]), as `core.sshCommand` takes it, made to connect to
/// `address` for `host` and to check the host key known for `host` at `port`: for a fetch pinned to the address it checked
/// ([`DenyInternal`]). `ssh` looks up a key under an alias as it is written, so the alias has the port as `known_hosts`
/// does, `[host]:2222`, when it is not 22. An option `command` gives for itself comes first, and `ssh` keeps the first. A
/// host that is not a plain host name is refused, since the command is read by a shell.
///
/// # Errors
///
/// When `host` has a character other than a letter, a digit, `.`, `-`, `_` or `:`.
pub fn pinned_ssh_command(command: &str, host: &str, port: u16, address: std::net::IpAddr) -> Result<String, Error> {
    if host.is_empty()
        || !host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | ':' | '_'))
    {
        return Err(Error::new(format!("the ssh host {host} is not a host name")));
    }
    let host = host.to_ascii_lowercase();
    let alias = if port == 22 { host } else { format!("[{host}]:{port}") };
    Ok(format!(
        "{command} -o HostName={address} -o 'HostKeyAlias={alias}' -o CheckHostIP=no"
    ))
}

/// The `ssh` command the operator set for git, which holds a deploy key or a wrapper of their own, as a shell reads it:
/// `GIT_SSH_COMMAND`, `core.sshCommand` of the repository at `dir` or else of the machine's or user's git configuration, or
/// the program `GIT_SSH` names; `ssh` when none is set.
///
/// # Errors
///
/// When the repository or its configuration cannot be read, or `ssh.variant` names a program that takes none of `ssh`'s
/// options, so no address can be pinned.
pub fn operator_ssh(dir: Option<&Path>) -> Result<String, Error> {
    if let Some(dir) = dir {
        let repo = gix::open(dir).map_err(|err| git_error("cannot open git repository", dir, err))?;
        return ssh_of(&repo);
    }
    let set = |name: &str| std::env::var(name).ok().filter(|value| !value.trim().is_empty());
    let globals = gix::config::File::from_globals()
        .map_err(|err| Error::new(format!("the git configuration was not read: {err}")))?;
    let conf = |key: &str| globals.string(key).map(|value| value.to_string());
    ssh_command_of(
        set("GIT_SSH_COMMAND").or_else(|| conf("core.sshCommand")),
        set("GIT_SSH"),
        set("GIT_SSH_VARIANT").or_else(|| conf("ssh.variant")).as_deref(),
    )
}

/// [`operator_ssh`] of an open repository, whose configuration has the machine's and the environment's in it.
fn ssh_of(repo: &gix::Repository) -> Result<String, Error> {
    let options = repo
        .ssh_connect_options()
        .map_err(|err| Error::new(format!("the ssh command of the git configuration was not read: {err}")))?;
    let variant = repo
        .config_snapshot()
        .string("ssh.variant")
        .map(|value| value.to_string());
    let command = options.command.map(|command| command.to_string_lossy().into_owned());
    let (command, program) = if options.disallow_shell {
        (None, command)
    } else {
        (command, None)
    };
    ssh_command_of(command, program, variant.as_deref())
}

/// [`ssh_of`] for what the server itself fetches: where the operator set no command, the system's `ssh` asks nothing
/// (`BatchMode`). A server started from a terminal has one, where a password, a passphrase or an unknown host key would
/// be asked for, and nobody may be there to answer.
fn server_ssh(repo: &gix::Repository) -> Result<String, Error> {
    let command = ssh_of(repo)?;
    let own = repo
        .ssh_connect_options()
        .is_ok_and(|options| options.command.is_none());
    Ok(if own {
        format!("{command} -o BatchMode=yes")
    } else {
        command
    })
}

fn ssh_command_of(command: Option<String>, program: Option<String>, variant: Option<&str>) -> Result<String, Error> {
    if let Some(variant) =
        variant.filter(|variant| !matches!(variant.to_ascii_lowercase().as_str(), "ssh" | "auto" | ""))
    {
        return Err(Error::new(format!(
            "the git configuration's ssh.variant is {variant}, which takes no ssh option, so its connection cannot be \
             held to the address that was checked: use OpenSSH's ssh for this server"
        )));
    }
    // a program is run as it is named, with no shell to split it
    let quoted = |program: String| format!("'{}'", program.replace('\'', "'\\''"));
    Ok(command
        .or_else(|| program.map(quoted))
        .unwrap_or_else(|| "ssh".to_string()))
}

/// Why an ssh host this server's own lookup does not find is refused, for a message.
pub fn unknown_ssh_host(host: &str) -> String {
    format!(
        "the ssh host {host} was not found by this server's own lookup, which it needs to check where it connects: an \
         alias of ~/.ssh/config, or a name that only a jump host knows, is not enough here. Give the host's own name or \
         address"
    )
}

/// Whether [`DenyInternal`] can hold `remote` to public addresses: https, http or ssh (the scp form too). Under it
/// `git://`, `file://`, a local path (a `None` here) and any other scheme are refused (SEC-BOS-90): their host or path
/// is not checked.
fn network_scheme(remote: Option<&RemoteUrl>) -> bool {
    remote.is_some_and(|remote| remote.scheme() != RemoteScheme::Git)
}

/// The remote `url` as it is fetched from ([`RemoteUrl`]), so gitoxide and the `ssh` it runs get the address that is
/// checked; `None` for a path or a `file://` URL, which has no host.
fn remote_of(url: &str) -> Result<Option<RemoteUrl>, Error> {
    let local = gix::url::parse(gix::bstr::BStr::new(url.trim().as_bytes()))
        .is_ok_and(|parsed| parsed.scheme == gix::url::Scheme::File);
    if local {
        return Ok(None);
    }
    RemoteUrl::parse(url)
        .map(Some)
        .map_err(|why| Error::new(format!("{} is not fetched: {why}", moqui_core::outbound::redacted(url))))
}

/// The `git` setting that sends a header with a fetch from the http or https `url`, to its scheme, host and port alone:
/// `http.<that>/.extraHeader`. A plain `http.extraHeader` goes with every request, those of `git-lfs` to the server the
/// repository's own `.lfsconfig` names among them. None for another scheme.
#[must_use]
pub fn header_setting(url: &str) -> Option<String> {
    let parts = moqui_lib::net::url_parts(url.trim())?;
    if !matches!(parts.scheme.as_str(), "http" | "https") {
        return None;
    }
    let host = parts.host?;
    let host = if host.contains(':') { format!("[{host}]") } else { host };
    let port = parts.port.map(|port| format!(":{port}")).unwrap_or_default();
    Some(format!("http.{}://{host}{port}/.extraHeader", parts.scheme))
}

/// The addresses of `remote`'s host that a fetch may connect to: with `public` those of a host that has no internal one
/// ([`DenyInternal`]), else those that are not a link-local or cloud metadata one.
fn addresses_of(
    remote: &RemoteUrl,
    public: bool,
) -> Result<Vec<std::net::SocketAddr>, Box<dyn std::error::Error + Send + Sync>> {
    if public {
        moqui_lib::net::guarded_addresses(remote.host(), remote.port())
    } else {
        moqui_lib::net::non_link_local_addresses(remote.host(), remote.port())
    }
}

/// Pin `repo`'s `ssh` to an address of an ssh remote's host: with `public` a public one ([`DenyInternal`]), else any but a
/// link-local or cloud metadata one. Nothing for another scheme. A host that does not resolve is refused, but where an
/// internal address is allowed and the instance is not a production one: it may be an alias of the user's `ssh`
/// configuration. The operator's own `ssh` command is extended, not replaced ([`operator_ssh`]).
fn pin_ssh(repo: &mut gix::Repository, remote: &RemoteUrl, public: bool) -> Result<(), Error> {
    if remote.scheme() != RemoteScheme::Ssh {
        return Ok(());
    }
    let host = remote.host();
    let addresses = match addresses_of(remote, public) {
        Err(err) if err.is::<std::io::Error>() => {
            if !public && !moqui_core::web::is_production() {
                return Ok(());
            }
            return Err(Error::new(format!("{} ({err})", unknown_ssh_host(host))));
        }
        other => other.map_err(|err| Error::new(format!("the ssh host {host}: {err}")))?,
    };
    let Some(address) = addresses.first() else {
        return Err(Error::new(format!("the ssh host {host} was not found")));
    };
    let command = pinned_ssh_command(&server_ssh(repo)?, host, remote.port(), address.ip())?;
    let mut config = repo.config_snapshot_mut();
    config
        .set_value(&gix::config::tree::Core::SSH_COMMAND, command.as_str())
        .and_then(|_| config.set_value(&gix::config::tree::Ssh::VARIANT, "ssh"))
        .map_err(|err| Error::new(format!("the ssh command could not be pinned: {err}")))?;
    config
        .commit()
        .map_err(|err| Error::new(format!("the ssh command could not be pinned: {err}")))?;
    Ok(())
}

/// The text to give gitoxide for `remote`: its own, but for a `git://` one, which has neither a client nor a command to
/// pin, the same at the address checked here, never a link-local or cloud metadata one.
fn fetched_from(remote: &RemoteUrl) -> Result<String, Error> {
    if remote.scheme() != RemoteScheme::Git {
        return Ok(remote.as_str().to_string());
    }
    addresses_of(remote, false)
        .map_err(|err| Error::new(format!("the git host {}: {err}", remote.host())))?
        .first()
        .and_then(|address| remote.at_address(address.ip()))
        .ok_or_else(|| Error::new(format!("the git host {} was not found", remote.host())))
}

/// The transport options of an http or https remote `url` whose requests go only to the hosts of the deployer's list and
/// never to a link-local or cloud metadata address, and with `public` only to public ones ([`DenyInternal`]). Its client
/// resolves through [`moqui_lib::http::NotLinkLocal`], or with `public` through [`moqui_lib::http::PublicOnly`] and with
/// no proxy (which would resolve the name itself), and refuses a request to such an address written out. With these
/// options gitoxide follows no redirect. The requests for the refs end by `until`, and any other once its server sent
/// nothing for `silence`. None for another scheme.
fn guarded_options(
    repo: &gix::Repository,
    url: &str,
    public: bool,
    until: Option<Instant>,
    silence: Duration,
) -> Result<Option<Box<dyn std::any::Any>>, Error> {
    use gix::error::ErrorExt as _;
    use gix::protocol::transport::client::blocking_io::http;
    let options = repo.transport_options(url, None).map_err(|err| {
        Error::new(format!(
            "the fetch options of {}: {err}",
            moqui_core::outbound::redacted(url)
        ))
    })?;
    let Some(options) = options else {
        return Ok(None);
    };
    let Ok(mut options) = options.downcast::<http::Options>() else {
        return Ok(None);
    };
    let mut asked = 0_u32;
    let backend = http::reqwest::Options {
        configure_client: Some(Box::new(move |builder| {
            // of the blocking client, for each read
            let builder = builder.timeout(silence);
            Ok(if public {
                builder
                    .no_proxy()
                    .dns_resolver(std::sync::Arc::new(moqui_lib::http::PublicOnly))
            } else {
                builder.dns_resolver(std::sync::Arc::new(moqui_lib::http::NotLinkLocal))
            })
        })),
        configure_request: Some(Box::new(move |request| {
            let refused = if public {
                moqui_lib::http::internal_literal(request.url())
            } else {
                moqui_lib::http::link_local_literal(request.url())
            };
            if refused {
                return Err(gix::error::message("the fetch was sent to an internal or link-local address").raise());
            }
            if let Some(refusal) = moqui_lib::http::outbound_refusal(request.url()) {
                return Err(gix::error::message!("{refusal}").raise());
            }
            // what comes before the pack (the refs) has no look at the flag of `within_limits`, so its requests end by
            // the limit of the whole; the pack's keeps the client's timeout, `silence` for each read
            asked += 1;
            if let Some(until) = until.filter(|_| asked <= 2) {
                *request.timeout_mut() = Some(until.saturating_duration_since(Instant::now()));
            }
            Ok(())
        })),
    };
    options.backend = Some(std::sync::Arc::new(std::sync::Mutex::new(backend)));
    Ok(Some(options))
}

/// gitoxide's text of a failed connect or fetch, as it is stored (`lastFetchError`) and answered: the user and password
/// of any URL in it (`https://user:password@host` is how gitoxide prints a transport's URL), the token and a basic
/// authorization value replaced by `***` (SEC-GIT-87).
pub(crate) fn redact_error(text: &str, token: Option<&str>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let start = at + 3;
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let authority_len = tail
            .find(|ch: char| {
                ch == '/' || ch == '?' || ch == '#' || ch.is_whitespace() || matches!(ch, '"' | '\'' | '`' | ')' | '>')
            })
            .unwrap_or(tail.len());
        let authority = &tail[..authority_len];
        match authority.rfind('@') {
            Some(user_end) => {
                out.push_str("***");
                out.push_str(&authority[user_end..]);
            }
            None => out.push_str(authority),
        }
        rest = &tail[authority_len..];
    }
    out.push_str(rest);
    crate::server::smart_http::redact(&out, token)
}

/// HTTPS credentials for a fetch.
#[derive(Clone, Debug, Default)]
pub(crate) struct Credentials {
    pub username: Option<String>,
    pub token: Option<String>,
}

/// What a fetch changed.
#[derive(Clone, Debug, Default)]
pub(crate) struct FetchOutcome {
    /// The branch's head after the fetch, or `None` when the remote branch has no commits.
    pub head: Option<ObjectId>,
    /// The local branches and tags before the fetch.
    pub before: Vec<(String, ObjectId)>,
    /// The local branches and tags that were created, moved or deleted.
    pub changes: Vec<RefChange>,
    /// The branches and tags a [`FetchGate`] refused, each with why: they stay as they were.
    pub refused: Vec<(String, String)>,
    /// The branch the remote's `HEAD` names, when it was asked ([`MirrorOptions::follow_head`]) and is mirrored.
    pub default_branch: Option<String>,
}

/// What of the remote a mirror keeps, and how much of its history. The default is every branch and tag, whole.
#[derive(Clone, Debug, Default)]
pub(crate) struct MirrorOptions {
    /// Full names and patterns with one `*` of the branches and tags kept (`refs/heads/main`, `refs/tags/v*`): every
    /// one when empty and `head` is not set.
    pub refs: Vec<String>,
    /// The branch the remote's `HEAD` names is kept too, whatever its name.
    pub head: bool,
    /// Ask what branch the remote's `HEAD` names, for a mirror whose row names none.
    pub follow_head: bool,
    /// The last commits kept of each branch and tag, as of each fetch; all of them when `None`.
    pub depth: Option<NonZeroU32>,
    /// The depth of the last fetch that worked, 0 for all of the history; `None` when that is not known. While it is
    /// `depth` a fetch that finds every ref where the mirror has it brings nothing.
    pub fetched_depth: Option<u32>,
}

impl MirrorOptions {
    /// The options a `fetchRefPattern` and a `fetchDepth` give: comma-separated patterns as a push mirror's
    /// `refPattern`, with no `from:to`, and `HEAD` for the remote's default branch.
    ///
    /// # Errors
    ///
    /// When a pattern is not of branches or tags, or names another place for them.
    pub(crate) fn parse(pattern: &str, depth: Option<i64>) -> Result<Self, String> {
        let separator = |ch: char| ch == ',' || ch.is_whitespace();
        let entries: Vec<&str> = pattern.split(separator).filter(|entry| !entry.is_empty()).collect();
        let (head, named): (Vec<&str>, Vec<&str>) = entries.into_iter().partition(|entry| *entry == "HEAD");
        let refs = if named.is_empty() {
            Vec::new()
        } else {
            let mut refs = Vec::new();
            for map in crate::mirror::mirror_maps(&named.join(","))? {
                if map.from != map.to {
                    return Err(format!(
                        "{}:{} gives a branch or tag another name, which a mirror's fetch does not",
                        map.from, map.to
                    ));
                }
                refs.push(map.from);
            }
            refs
        };
        let depth = match depth {
            None | Some(0) => None,
            Some(depth) => Some(
                u32::try_from(depth)
                    .ok()
                    .filter(|depth| *depth < i32::MAX as u32)
                    .and_then(NonZeroU32::new)
                    .ok_or_else(|| format!("a depth is a number of commits, not {depth}"))?,
            ),
        };
        Ok(Self {
            refs,
            head: !head.is_empty(),
            depth,
            ..Self::default()
        })
    }

    fn asks_head(&self) -> bool {
        self.head || self.follow_head
    }

    /// The refspecs of the fetch: each pattern into [`INCOMING`], and `HEAD` with no place of its own.
    fn specs(&self) -> Vec<String> {
        let all: Vec<String> = MIRRORED.iter().map(|prefix| format!("{prefix}*")).collect();
        let refs = if self.refs.is_empty() && !self.head {
            &all
        } else {
            &self.refs
        };
        let mut specs: Vec<String> = refs
            .iter()
            .map(|name| format!("+{name}:{INCOMING}{}", name.trim_start_matches("refs/")))
            .collect();
        if self.asks_head() {
            specs.push("HEAD".to_string());
        }
        specs
    }

    /// How deep to fetch into `store`: `HEAD` and the rest to `depth`; all of what an earlier depth cut when there is
    /// none any more.
    fn shallow(&self, store: &FsStore) -> Result<gix::remote::fetch::Shallow, Error> {
        use gix::remote::fetch::Shallow;
        Ok(match self.depth {
            Some(depth) => Shallow::DepthAtRemote(depth),
            None if self.reshapes() && store.shallow()?.is_some() => Shallow::undo(),
            None => Shallow::NoChange,
        })
    }

    /// Whether the history kept is to become another length than the last fetch left it, as far as that is known.
    fn reshapes(&self) -> bool {
        self.fetched_depth != Some(self.depth.map_or(0, NonZeroU32::get))
    }
}

/// A ref's full name and what it points to.
type NamedRef = (String, ObjectId);

/// The branches and tags of the remote a mirror keeps, from what its fetch was told of the remote's refs, and the branch
/// its `HEAD` names.
fn remote_refs(map: &gix::remote::fetch::RefMap, options: &MirrorOptions) -> (Vec<NamedRef>, Option<NamedRef>) {
    use gix::protocol::handshake::Ref;
    let mut head = None;
    let mut refs = std::collections::BTreeMap::new();
    for mapping in &map.mappings {
        let gix::remote::fetch::refmap::Source::Ref(reference) = &mapping.remote else {
            continue;
        };
        let (name, Some(id), _) = reference.unpack() else {
            continue;
        };
        let (name, id) = (name.to_string(), id.to_owned());
        if name == "HEAD" {
            if let Ref::Symbolic { target, .. } = reference {
                head = Some((target.to_string(), id)).filter(|(target, _)| target.starts_with("refs/heads/"));
            }
        } else if MIRRORED.iter().any(|prefix| name.starts_with(prefix)) {
            refs.insert(name, id);
        }
    }
    if let Some((name, id)) = head.as_ref().filter(|_| options.head) {
        refs.insert(name.clone(), *id);
    }
    (refs.into_iter().collect(), head)
}

/// Asked by a mirror's fetch once the remote's objects are in the store and before a branch or tag moves, with the
/// store, the branches and tags before and the changes the fetch would make: why each change it refuses is refused,
/// by its index (the gitECA pre events of source `fetch`).
pub(crate) type FetchGate<'a> =
    &'a mut dyn FnMut(&FsStore, &[(String, ObjectId)], &[RefChange]) -> Vec<(usize, String)>;

/// Where a mirror's fetch keeps the remote's branches and tags until its gate has passed them and its fence holds: no
/// ref a clone is given.
const INCOMING: &str = "refs/moqui-incoming/";

/// A repository beside a mirror's own objects, which a fetch writes to while a malware scanner is set: what the scan
/// refuses was never among the objects the mirror gives by their ids. It reads the mirror's through `alternates` and has
/// its refs, so the fetch brings only what is new. Its directory goes when it is dropped.
struct Staging {
    path: PathBuf,
    store: FsStore,
}

impl Staging {
    /// The directory's name in the mirror's.
    const DIR: &'static str = "moqui-incoming";

    /// Remove what a server that stopped in a fetch left in `mirror`.
    fn clear(mirror: &FsStore) -> Result<(), Error> {
        let path = mirror.path.join(Self::DIR);
        if path.exists() {
            std::fs::remove_dir_all(&path)
                .map_err(|err| git_error("cannot remove a fetch cut short in", &path, err))?;
        }
        Ok(())
    }

    fn beside(mirror: &FsStore, branch: &str, refs: &[(String, ObjectId)]) -> Result<Self, Error> {
        let path = mirror.path.join(Self::DIR);
        let failed = |err: std::io::Error| git_error("cannot stage a fetch in", &path, err);
        FsStore::init(&path, branch)?;
        let objects = std::path::absolute(mirror.path.join("objects")).map_err(failed)?;
        let info = path.join("objects").join("info");
        std::fs::create_dir_all(&info).map_err(failed)?;
        std::fs::write(info.join("alternates"), format!("{}\n", objects.display())).map_err(failed)?;
        let mut packed = String::from("# pack-refs with: peeled fully-peeled sorted \n");
        let mut refs: Vec<&(String, ObjectId)> = refs.iter().collect();
        refs.sort();
        for (name, id) in refs {
            packed.push_str(&format!("{id} {name}\n"));
        }
        std::fs::write(path.join("packed-refs"), packed).map_err(failed)?;
        // where the mirror's history was cut: the fetch says so to the remote, and changes it here
        let shallow = mirror.path.join(SHALLOW);
        if shallow.is_file() {
            std::fs::copy(&shallow, path.join(SHALLOW)).map_err(failed)?;
        }
        let store = FsStore::open(&path)?;
        Ok(Self { path, store })
    }

    /// Move the packs the fetch wrote to the mirror, each index after its pack, and where its history is cut now.
    fn keep(&self, mirror: &FsStore) -> Result<(), Error> {
        let to = mirror.path.join("objects").join("pack");
        let failed = |err: std::io::Error| git_error("cannot keep a fetch in", &to, err);
        std::fs::create_dir_all(&to).map_err(failed)?;
        let mut files: Vec<PathBuf> = std::fs::read_dir(self.path.join("objects").join("pack"))
            .map_err(failed)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<_, _>>()
            .map_err(failed)?;
        files.retain(|file| file.extension().is_some_and(|kind| kind == "pack" || kind == "idx"));
        files.sort_by_key(|file| file.extension().is_some_and(|kind| kind == "idx"));
        for file in files {
            if let Some(name) = file.file_name() {
                durable::take(&file, &to.join(name))?;
            }
        }
        durable::names(&to)?;
        let (from, to) = (self.path.join(SHALLOW), mirror.path.join(SHALLOW));
        if from.is_file() {
            durable::take(&from, &to)?;
        } else if to.is_file() {
            std::fs::remove_file(&to).map_err(failed)?;
        }
        durable::names(&mirror.path)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_dir_all(&self.path) {
            tracing::error!("cannot remove {}: {err}", self.path.display());
        }
    }
}

/// The pack a fetch received, with its index. Its `.keep` file, which keeps a garbage collection from it, is removed when
/// the fetch ends: gitoxide removes it only where it moved a ref itself, which it does not when all that is fetched is
/// `HEAD`.
#[derive(Default)]
struct Received {
    files: Vec<PathBuf>,
    keep: Option<PathBuf>,
}

impl Drop for Received {
    fn drop(&mut self) {
        let Some(keep) = &self.keep else { return };
        // one of a staging went with it
        if let Err(err) = std::fs::remove_file(keep) {
            if err.kind() != std::io::ErrorKind::NotFound {
                tracing::error!("cannot remove {}: {err}", keep.display());
            }
        }
    }
}

impl Received {
    fn of(outcome: gix::remote::fetch::Outcome) -> Self {
        match outcome.status {
            gix::remote::fetch::Status::Change { write_pack_bundle, .. } => Self {
                files: [write_pack_bundle.data_path, write_pack_bundle.index_path]
                    .into_iter()
                    .flatten()
                    .collect(),
                keep: write_pack_bundle.keep_path,
            },
            gix::remote::fetch::Status::NoPackReceived { .. } => Self::default(),
        }
    }
}

/// The file of a repository that names the commits its history was cut at.
const SHALLOW: &str = "shallow";

/// The refs a mirror may keep: branches and tags.
const MIRRORED: [&str; 2] = ["refs/heads/", "refs/tags/"];

fn mirrored_refs(store: &FsStore) -> Result<Vec<(String, ObjectId)>, Error> {
    let mut refs = Vec::new();
    for prefix in MIRRORED {
        refs.extend(store.list_refs(prefix)?);
    }
    Ok(refs)
}

/// Whether a stored access token may be offered to `url`: an `https://` or `ssh://` address, or an scp-like ssh one
/// (`git@host:path`); never a plain `http://` or `git://` one, nor a local path.
pub(crate) fn token_offered_to(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    if let Some((scheme, _)) = lower.split_once("://") {
        return scheme == "https" || scheme == "ssh";
    }
    // scp-like: user@host:path, with no slash before the colon
    lower
        .split_once(':')
        .is_some_and(|(host, _)| !host.is_empty() && !host.contains('/'))
}

/// Where the server of `remote` redirects a fetch, asked once a fetch failed; `None` when it does not. The question goes
/// to the address the fetch did, under the same guard, with no credential.
fn redirect_of(remote: &RemoteUrl, public: bool) -> Option<String> {
    use moqui_lib::http::{Method, OpenRequest, RestClient};
    let answer = RestClient::new()
        .private_network(!public)
        .timeout(std::time::Duration::from_secs(10))
        .redirects(0, false)
        .open(OpenRequest {
            method: Method::Get,
            url: remote.info_refs()?,
            headers: Vec::new(),
            body: None,
            timeout: None,
        })
        .ok()?;
    if !matches!(answer.status, 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let (_, location) = answer
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("location"))?;
    remote.redirected(location)
}

/// How long a fetch from another server may take and how much it may bring: `git-server` `remote-fetch-max-seconds` and
/// `remote-fetch-max-bytes`, 0 for no limit.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FetchLimits {
    pub time: Option<Duration>,
    pub bytes: Option<u64>,
}

/// The limits when `git-server` does not say: room for the first fetch of a very large repository over a slow line.
const DEFAULT_FETCH_SECONDS: u64 = 2 * 60 * 60;
const DEFAULT_FETCH_BYTES: u64 = 8 * 1024 * 1024 * 1024;

/// How long nothing may come from an http or https server that is asked for a pack. A connection outlives a network that is
/// away for longer than the 30 seconds an HTTP client waits by itself, and a pack of gigabytes is not begun again for it;
/// git waits without end.
const PACK_SILENCE: Duration = Duration::from_secs(5 * 60);

impl FetchLimits {
    pub(crate) fn of_conf() -> Self {
        let limit = |name: &str, default: u64| {
            let limit = crate::setting(name).trim().parse::<u64>().unwrap_or(default);
            (limit > 0).then_some(limit)
        };
        Self {
            time: limit("remote-fetch-max-seconds", DEFAULT_FETCH_SECONDS).map(Duration::from_secs),
            bytes: limit("remote-fetch-max-bytes", DEFAULT_FETCH_BYTES),
        }
    }
}

/// The bytes of the packs of the repository at `path`, one that is still being received included.
fn pack_bytes(path: &Path) -> u64 {
    std::fs::read_dir(path.join("objects").join("pack"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.metadata().ok())
        .fold(0, |total, file| total.saturating_add(file.len()))
}

/// Remove what fetches cut short by the end of their server, or of its power, left in the mirror at `path`: packs half
/// written, which can be gigabytes; a pack that is not whole though it has its name, of a power cut before it was forced
/// onto the disk; and the refs the fetch keeps its own under, which may name what is not there. For the mirror's one
/// writer: its fetch, which holds its turn and its lease. What is left only takes space, so an error is the log's.
fn clear_cut_short(path: &Path) {
    let remove = |left: &Path| match std::fs::remove_file(left) {
        Ok(()) => tracing::info!("removed {}, which a fetch cut short left", left.display()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => tracing::error!("cannot remove {}, which a fetch cut short left: {err}", left.display()),
    };
    for entry in std::fs::read_dir(path.join("objects").join("pack"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let file = entry.path();
        // gitoxide writes a pack and its index under such a name until they are whole
        if entry.file_name().to_string_lossy().starts_with(".tmp") {
            remove(&file);
        } else if file.extension().is_some_and(|kind| kind == "idx") && !is_whole(&file) {
            // the index before its pack: a reader finds a pack by its index
            remove(&file);
            remove(&file.with_extension("pack"));
        }
    }
    let incoming = path.join(INCOMING);
    match std::fs::remove_dir_all(&incoming) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
            tracing::error!(
                "cannot remove {}, which a fetch cut short left: {err}",
                incoming.display()
            );
        }
        _ => {}
    }
}

/// Whether the pack of the index `index` ends with the checksum that the index has for it. What a power cut takes of a file
/// that was not forced onto the disk is its end, or all of it. One that cannot be read is taken as whole.
fn is_whole(index: &Path) -> bool {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let end = |path: &Path, back: i64| -> std::io::Result<Option<[u8; 20]>> {
        let mut file = std::fs::File::open(path)?;
        if file.metadata()?.len() < back.unsigned_abs() {
            return Ok(None);
        }
        let mut sum = [0; 20];
        file.seek(SeekFrom::End(-back))?;
        file.read_exact(&mut sum)?;
        Ok(Some(sum))
    };
    // an index ends with its pack's checksum and its own
    match (end(index, 40), end(&index.with_extension("pack"), 20)) {
        (Ok(expected), Ok(found)) => expected.is_some() && expected == found && found != Some([0; 20]),
        (_, Err(err)) if err.kind() == std::io::ErrorKind::NotFound => false,
        _ => true,
    }
}

/// Run `receive`, which brings a pack into the repository at `path`, and tell it to `stop` once it passes `limits`:
/// gitoxide looks at the flag at each read, and the connection of an ssh or `git://` remote ends by it
/// ([`crate::watched`]); it ends with an error and removes the pack it had begun. What it answered, and which limit it
/// passed.
fn within_limits<T>(
    path: &Path,
    until: Option<Instant>,
    limits: FetchLimits,
    stop: &crate::watched::Stop,
    receive: impl FnOnce(&AtomicBool) -> T,
) -> (T, Option<String>) {
    let had = pack_bytes(path);
    let (done, ended) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|scope| {
        let watch = scope.spawn(move || loop {
            match ended.recv_timeout(Duration::from_millis(500)) {
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                _ => return None,
            }
            let passed = if until.is_some_and(|until| Instant::now() >= until) {
                "remote-fetch-max-seconds"
            } else if limits
                .bytes
                .is_some_and(|most| pack_bytes(path).saturating_sub(had) > most)
            {
                "remote-fetch-max-bytes"
            } else {
                continue;
            };
            stop.now();
            return Some(format!("it passed git-server {passed}"));
        });
        let out = receive(stop.flag());
        drop(done);
        (out, watch.join().ok().flatten())
    })
}

/// The transport of an ssh or `git://` `remote` that ends once the fetch is told to `stop` ([`crate::watched`]). None for
/// another scheme, whose client has a timeout for each read or reads a directory, and for ssh by a program that takes
/// none of OpenSSH's options.
fn watched_transport(
    repo: &gix::Repository,
    remote: &gix::Remote<'_>,
    stop: &crate::watched::Stop,
) -> Result<Option<Box<dyn gix::protocol::transport::client::blocking_io::Transport + Send>>, Error> {
    let (url, version) = remote
        .sanitized_url_and_version(gix::remote::Direction::Fetch)
        .map_err(|err| Error::new(format!("the remote's address was not taken: {err}")))?;
    match url.scheme {
        gix::url::Scheme::Git => Ok(Some(crate::watched::git_transport(&url, version, stop)?)),
        gix::url::Scheme::Ssh => Ok(server_ssh(repo)
            .ok()
            .map(|command| Box::new(crate::watched::SshTransport::new(url, command, version, stop)) as Box<_>)),
        _ => Ok(None),
    }
}

/// Fetch `url` into the bare repository at `path` (created when it is not there), replacing local refs with the
/// remote's: a remote repository is a mirror. With `mirror` the branches and tags of its [`MirrorOptions`] are fetched
/// and a local one that is not among them now is deleted (gix does not prune); without it only `branch`, for an import. A mirror's refs are fetched
/// under [`INCOMING`] first, and a local branch or tag changes only when the `gate`, if any, passes that change, and
/// once `fence` passes right before the refs are written: the fetch itself is a long network read, and a cluster
/// member whose lease lapsed during it writes nothing (`Lease::check`). It ends with an error past [`FetchLimits`].
pub(crate) fn fetch(
    path: &Path,
    url: &str,
    branch: &str,
    credentials: &Credentials,
    mirror: Option<&MirrorOptions>,
    gate: Option<FetchGate<'_>>,
    fence: &dyn Fn() -> Result<(), Error>,
) -> Result<FetchOutcome, Error> {
    let store = FsStore::init(path, branch)?;
    let before = mirrored_refs(&store)?;
    let limits = FetchLimits::of_conf();
    let until = limits.time.map(|time| Instant::now() + time);
    let deny_internal = DENY_INTERNAL.with(std::cell::Cell::get);
    let remote = remote_of(url)?;
    if deny_internal && !network_scheme(remote.as_ref()) {
        return Err(Error::new(format!(
            "{} is not fetched: only an https, http or ssh address is, while internal addresses are denied",
            moqui_core::outbound::redacted(url)
        )));
    }
    if mirror.is_some() {
        Staging::clear(&store)?;
        clear_cut_short(&store.path);
    }
    let staging = if mirror.is_some() && moqui_core::resource::malware::is_on() {
        Some(Staging::beside(&store, branch, &before)?)
    } else {
        None
    };
    // where the fetch writes: the mirror itself, but for one whose files are scanned first
    let fetched_to = staging.as_ref().map_or(&store, |staging| &staging.store);
    let mut repo = fetched_to.local();
    // with internal addresses allowed the list still holds, and a link-local address is refused all the same
    let mut guarded = None;
    let fetched = match &remote {
        Some(remote) => {
            if let Some(refusal) = remote.list_refusal() {
                return Err(Error::new(refusal));
            }
            pin_ssh(&mut repo, remote, deny_internal)?;
            if remote.is_web() && remote.host().parse::<std::net::IpAddr>().is_ok() {
                // the client refuses such an address too, with no more than that the fetch failed
                addresses_of(remote, deny_internal).map_err(|err| Error::new(format!("the fetch's host: {err}")))?;
            }
            guarded = guarded_options(&repo, remote.as_str(), deny_internal, until, PACK_SILENCE)?;
            fetched_from(remote)?
        }
        None => url.to_string(),
    };
    let url = fetched.as_str();
    let specs: Vec<String> = match mirror {
        Some(options) => options.specs(),
        None => vec![format!("+refs/heads/{branch}:refs/heads/{branch}")],
    };
    let shallow = match mirror {
        Some(options) => options.shallow(fetched_to)?,
        None => gix::remote::fetch::Shallow::NoChange,
    };
    // the address that was checked, never where a `url.<base>.insteadOf` of the machine's git configuration sends it
    let web = remote.filter(RemoteUrl::is_web);
    let remote = repo
        .remote_at_without_url_rewrite(url)
        .map(|remote| remote.with_fetch_tags(gix::remote::fetch::Tags::None))
        .and_then(|remote| remote.with_refspecs(specs.iter().map(String::as_str), gix::remote::Direction::Fetch))
        .map_err(|err| Error::new(format!("bad git remote {}: {err}", moqui_core::outbound::redacted(url))))?;
    let secret = credentials.token.clone();
    if secret
        .as_deref()
        .is_some_and(moqui_core::entity::field_rw::is_decrypt_failed)
    {
        return Err(Error::new(format!(
            "{} is not fetched: the repository's access token could not be decrypted; the server's log says why",
            moqui_core::outbound::redacted(url)
        )));
    }
    let stop = crate::watched::Stop::default();
    let watched = watched_transport(&repo, &remote, &stop).map_err(|err| {
        Error::new(format!(
            "cannot connect to {}: {}",
            moqui_core::outbound::redacted(url),
            err.message()
        ))
    })?;
    let connection = match watched {
        Some(transport) => Ok(remote.to_connection_with_transport(transport)),
        None => remote.connect(gix::remote::Direction::Fetch),
    };
    let connection = connection.map_err(|err| {
        Error::of_kind(
            fetch_error_kind(&err),
            format!(
                "cannot connect to {}: {}",
                moqui_core::outbound::redacted(url),
                redact_error(&err.to_string(), secret.as_deref())
            ),
        )
    })?;
    let connection = match guarded {
        Some(options) => connection.with_transport_options(options),
        None => connection,
    };
    let username = credentials.username.clone().unwrap_or_default();
    // a mirror's token answers the remote's credential request only over https or ssh, a mirror stored before that
    // rule included (SEC-FIL-101)
    let token = match credentials.token.clone() {
        Some(_) if !token_offered_to(url) => {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            tracing::warn!(
                "Mirror {name}: its access token is not offered to {}, which is not https or ssh",
                moqui_core::outbound::redacted(url)
            );
            None
        }
        token => token,
    };
    let connection = connection.with_credentials(move |action| match action {
        gix::credentials::helper::Action::Get(context) => {
            Ok(token.clone().map(|password| gix::credentials::protocol::Outcome {
                credentials: gix::sec::identity::Credentials::UsernamePassword {
                    username: if username.is_empty() {
                        "git".to_string()
                    } else {
                        username.clone()
                    },
                    password,
                    oauth_refresh_token: None,
                },
                next: context.into(),
            }))
        }
        _ => Ok(None),
    });
    // the refs the remote has, and whether anything was asked of it beyond them: not when the mirror is as they are
    // to the end of this function, once the refs are written
    let mut received = Received::default();
    let (outcome, passed) = within_limits(&fetched_to.path, until, limits, &stop, |interrupt| {
        let prepare = connection.prepare_fetch(gix::progress::Discard, gix::remote::ref_map::Options::default())?;
        let found = mirror
            .map(|options| remote_refs(prepare.ref_map(), options))
            .unwrap_or_default();
        let current = |options: &MirrorOptions| {
            let mut had = before.clone();
            had.sort();
            !options.reshapes() && had == found.0
        };
        if mirror.is_some_and(current) {
            return Ok(found);
        }
        prepare
            .with_shallow(shallow)
            .receive(gix::progress::Discard, interrupt)
            .map(|outcome| {
                received = Received::of(outcome);
                found
            })
    });
    let (incoming, remote_head) = outcome.map_err(|err| {
        let shown = moqui_core::outbound::redacted(url);
        if let Some(passed) = &passed {
            return Error::new(format!("fetching {shown} was ended: {passed}"));
        }
        // the answer has gitoxide's first line; what was under it (a connection cut, a full disk, a broken pack) is for
        // the log, as it can say more of the network than who asked may know
        let causes = error_text(&err);
        if causes.lines().count() > 1 {
            let causes = redact_error(&causes, secret.as_deref());
            tracing::warn!("fetching {shown} failed: {}", causes.trim_end().replace('\n', ": "));
        }
        // gitoxide says of a redirect it refused only that the handshake failed, as of a repository that is not there
        let text = match web.as_ref().and_then(|remote| redirect_of(remote, deny_internal)) {
            Some(to) => format!(
                "{shown} redirects to {to}, and a fetch follows no redirect: give that address for the repository if \
                     it is right"
            ),
            None => format!(
                "fetching {shown}: {}",
                redact_error(&err.to_string(), secret.as_deref())
            ),
        };
        Error::of_kind(fetch_error_kind(&err), text)
    })?;
    // before a ref names what came; what is staged is forced as it is taken to the mirror
    if staging.is_none() {
        let mut files = std::mem::take(&mut received.files);
        files.push(store.path.join(SHALLOW));
        if mirror.is_none() {
            // gitoxide moved the branch itself
            files.push(store.path.join(super::ops::branch_ref(branch)));
        }
        durable::files(&store.path, &files)?;
    }
    let mut refused = Vec::new();
    if mirror.is_some() {
        let remote_names: HashSet<&str> = incoming.iter().map(|(name, _)| name.as_str()).collect();
        let staged = fetched_to.list_refs(INCOMING)?;
        let mut changes: Vec<RefChange> = before
            .iter()
            .filter(|(name, _)| !remote_names.contains(name.as_str()))
            .map(|(name, id)| RefChange {
                name: name.clone(),
                old: Some(*id),
                new: None,
            })
            .collect();
        let had: HashMap<&str, ObjectId> = before.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        for (name, id) in incoming {
            let old = had.get(name.as_str()).copied();
            if old != Some(id) {
                changes.push(RefChange {
                    name,
                    old,
                    new: Some(id),
                });
            }
        }
        let tips: Vec<ObjectId> = changes.iter().filter_map(|change| change.new).collect();
        let haves: Vec<ObjectId> = before.iter().map(|(_, id)| *id).collect();
        let place = format!("git fetch from {}", moqui_core::outbound::redacted(url));
        // a file the malware scan refuses keeps every ref where it is; the next fetch scans again
        let declined = match crate::server::scan::scan_new(fetched_to, &tips, &haves, &place) {
            Ok(()) => {
                if let Some(staging) = &staging {
                    staging.keep(&store)?;
                }
                gate.map_or_else(Vec::new, |gate| gate(&store, &before, &changes))
            }
            Err(err) => (0..changes.len())
                .map(|index| (index, err.message().to_string()))
                .collect(),
        };
        let mut edits = Vec::new();
        for (index, change) in changes.iter().enumerate() {
            match declined.iter().find(|(refused, _)| *refused == index) {
                Some((_, reason)) => refused.push((change.name.clone(), reason.clone())),
                None => edits.push(RefEdit {
                    name: change.name.clone(),
                    expected: change.old,
                    new: change.new,
                }),
            }
        }
        // right before the refs move: the lease may have lapsed while the fetch read the network (what it staged
        // is left under INCOMING, which the next fetch replaces)
        fence()?;
        for (edit, outcome) in edits.iter().zip(store.update_refs(&edits, false)?) {
            if outcome != RefOutcome::Updated {
                tracing::warn!("{} of {} was not fetched: it moved", edit.name, path.display());
            }
        }
        let done: Vec<RefEdit> = staged
            .into_iter()
            .map(|(name, id)| RefEdit {
                name,
                expected: Some(id),
                new: None,
            })
            .collect();
        // those of a staging go with it
        if staging.is_none() {
            store.update_refs(&done, false)?;
        }
    }
    let after = mirrored_refs(&store)?;
    let default_branch = remote_head
        .filter(|(name, _)| after.iter().any(|(kept, _)| kept == name))
        .and_then(|(name, _)| name.strip_prefix("refs/heads/").map(str::to_string));
    Ok(FetchOutcome {
        head: store.read_ref(&super::ops::branch_ref(default_branch.as_deref().unwrap_or(branch)))?,
        default_branch,
        changes: ref_changes(&before, &after),
        before,
        refused,
    })
}

/// The kind of a failed fetch, from gix's error and its sources: a credential the remote asks for or refuses
/// (`Unauthorized`), a repository or branch that is not there (`NotFound`), else `General`, a fault (a connection that
/// failed, a broken pack, a program not found). gix's own classes come first (`gix::error::classify`: `Unauthenticated`,
/// and `NotFound` where gix said so, never one it reads from an I/O error's kind, as a local file's or program's would
/// pass for the remote's), then its text and the remote's ([`fetch_text_kind`]), as an HTTP 404 has no class.
fn fetch_error_kind(err: &(dyn std::error::Error + 'static)) -> ErrorKind {
    let mut not_found = false;
    for found in gix::error::classify(err) {
        match found.class() {
            gix::error::Class::Unauthenticated => return ErrorKind::Unauthorized,
            gix::error::Class::NotFound if found.io_kind().is_none() => not_found = true,
            _ => {}
        }
    }
    if not_found {
        return ErrorKind::NotFound;
    }
    fetch_text_kind(&error_text(err))
}

/// What `err` and each error under it say, a line each.
pub(crate) fn error_text(err: &(dyn std::error::Error + 'static)) -> String {
    let mut text = String::new();
    let mut current = Some(err);
    while let Some(found) = current {
        text.push_str(&found.to_string());
        text.push('\n');
        current = found.source();
    }
    text
}

/// [`fetch_error_kind`] by gix's text and the remote's: HTTP 401 and 403, credentials asked for with none to give or
/// not accepted, an SSH key refused;
/// HTTP 404, a refspec that matched none of the remote's refs, a repository the remote does not have.
fn fetch_text_kind(text: &str) -> ErrorKind {
    const UNAUTHORIZED: [&str; 6] = [
        "were not accepted",
        "No credentials were returned",
        "HTTP status 401",
        "HTTP status 403",
        "Permission denied (publickey",
        "Authentication failed",
    ];
    const NOT_FOUND: [&str; 5] = [
        "HTTP status 404",
        "matched any of the",
        "Repository not found",
        "does not appear to be a git repository",
        "not a git repository",
    ];
    if UNAUTHORIZED.iter().any(|said| text.contains(said)) {
        ErrorKind::Unauthorized
    } else if NOT_FOUND.iter().any(|said| text.contains(said)) {
        ErrorKind::NotFound
    } else {
        ErrorKind::General
    }
}

#[cfg(test)]
#[path = "fs_tests.rs"]
mod tests;
