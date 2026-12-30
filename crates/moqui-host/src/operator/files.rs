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

//! `moqui operator` on a runtime's files, with no server (plans/archive/Sealed-Secrets.md §3.3): the commands that need
//! only `seal.json` (`status`, `init`, `rekey`, `rotate-root`, `export-seal`) run in this process on the keeper of the
//! runtime in the working directory, under the seal file's lock, by the same handler the operator socket runs
//! ([`super::commands::run`]), and `end-links`, `git-lfs`, `secret-accept` and `keyring-reset` work on the
//! runtime's database ([`super::end_links::with_stopped`]). The others act on a running server and say so. When a server answers on a socket
//! of the runtime this client may not send to (its own `db/operator.sock` for root, or the conf's `seal@socket`), the
//! files are not touched: that server holds the seal, and `--socket` reaches it. What a command changes or gives out is
//! recorded in the runtime's log files, as a server records it, or for a user who does not own the runtime in the
//! system's log.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use moqui_core::seal::Keeper;
use moqui_lib::error::Error;
use moqui_lib::node::MNode;
use serde_json::Value;
use zeroize::Zeroizing;

use super::peer::Access;

/// The commands that need only `seal.json`.
const ON_FILES: &[&str] = &["status", "init", "rekey", "rotate-root", "export-seal"];

/// The commands among them that write it.
const WRITES: &[&str] = &["init", "rekey", "rotate-root"];

/// The seal of the runtime in the working directory, worked on in this process.
pub(crate) struct Files {
    keeper: Arc<Keeper>,
    runtime: PathBuf,
    framework: PathBuf,
    /// The merged conf, for its `logging` settings.
    conf: MNode,
    /// Whether this process writes the runtime's log files ([`Self::log`]): the command line's, not a test's.
    logs: bool,
}

impl Files {
    /// The keeper of the runtime in the working directory, with its conf merged as a boot merges it.
    ///
    /// # Errors
    ///
    /// The conf does not merge, `seal.json` cannot be read, or a server answers on a socket of the runtime that this
    /// client does not send to by itself.
    pub(crate) fn open() -> Result<Self, Error> {
        let (runtime, framework) = crate::runtime_framework_dirs();
        let mut files = Self::open_in(runtime, &framework)?;
        files.logs = true;
        Ok(files)
    }

    /// [`Self::open`] for the runtime `runtime` with its framework at `framework`.
    ///
    /// # Errors
    ///
    /// As [`Self::open`].
    pub(crate) fn open_in(runtime: PathBuf, framework: &Path) -> Result<Self, Error> {
        let (keeper, gate) = moqui_core::seal::offline_keeper(&runtime, framework)
            .map_err(|err| Error::new(format!("could not read the seal of {}: {err}", runtime.display())))?;
        let mut others = Vec::new();
        if rustix::process::geteuid().is_root() {
            // root never sends to a socket in a directory the server's own user can write (`client::socket_path`)
            others.push(runtime.join("db").join("operator.sock"));
        }
        let named = moqui_core::context::conf_env::conf_attribute(&gate.conf, "seal@socket");
        if !named.is_empty() {
            others.push(PathBuf::from(named));
        }
        if let Some(serving) = others.iter().find(|socket| answers(socket)) {
            return Err(Error::new(format!(
                "a server answers on {}: it holds this runtime's seal, so its files are not changed under it; send \
                 the command there with `moqui operator --socket {} ...`",
                serving.display(),
                serving.display()
            )));
        }
        Ok(Self {
            keeper,
            runtime,
            framework: framework.to_path_buf(),
            conf: gate.conf,
            logs: false,
        })
    }

    /// Write the log of a command that changes something to the runtime's log files, so its record is there with the
    /// server's; a user who does not own the runtime writes nothing in it, and the record goes to the system's log
    /// ([`super::syslog`]). The terminal shows the errors, and all of it where the command boots the runtime (`all`).
    fn log(&self, all: bool) {
        if !self.logs {
            return;
        }
        if all {
            crate::logging::install();
        } else {
            crate::logging::install_with_console(Some(tracing::Level::ERROR));
        }
        if self.check_owner().is_ok() {
            crate::logging::attach_files_by(&self.runtime, |name| {
                moqui_core::context::conf_env::conf_attribute(&self.conf, &format!("logging@{name}"))
            });
        } else if !super::syslog::open() {
            tracing::error!(
                "This command is recorded nowhere: the log files of {} are another user's, and this host has no system \
                 log. Keep note of it",
                self.runtime.display()
            );
        }
    }

    /// The seal file worked on.
    pub(crate) fn seal_path(&self) -> &Path {
        self.keeper.path()
    }

    /// Run one request as the socket would, its texts cleared once read: the answer when `ok`, else its error.
    ///
    /// # Errors
    ///
    /// A command that acts on a running server, a write by a user who does not own the runtime's files, or a refused
    /// command (its error text).
    pub(crate) fn call(&self, mut request: Value) -> Result<Value, Error> {
        let command = request["command"].as_str().unwrap_or_default().to_string();
        let uid = rustix::process::getuid().as_raw();
        if command == "end-links" {
            let ask = super::end_links::Ask::of(&request)?;
            self.check_owner()?;
            return super::end_links::stopped(&self.runtime, &self.framework, &ask, uid);
        }
        if command == "git-lfs" {
            let ask = super::git_lfs::Ask::of(&request)?;
            self.check_owner()?;
            return super::git_lfs::stopped(&self.runtime, &self.framework, &ask);
        }
        if command == "keyring-reset" {
            if request["force"] != Value::Bool(true) {
                return Err(Error::new(super::commands::RESET_UNACCEPTED));
            }
            self.check_owner()?;
            self.log(true);
            // the way on where the server does not start, as the database's keys and secrets are of a seal that is lost
            let purpose = request["name"].as_str().unwrap_or_default().trim().to_string();
            let opened = Arc::new(AtomicBool::new(false));
            let (given_up, seen) = (purpose.clone(), Arc::clone(&opened));
            let answer = super::end_links::with_stopped(&self.runtime, &self.framework, false, move |factory| {
                let keeper = factory
                    .seal_keeper()
                    .filter(|keeper| keeper.is_unsealed())
                    .ok_or_else(|| Error::new("this runtime's seal is not open"))?;
                seen.store(true, Ordering::SeqCst);
                super::commands::reset_stopped(&keeper, factory.entity(), &given_up, uid)
                    .map_err(|err| Error::new(err.message()))
            });
            if answer.is_err() && !opened.load(Ordering::SeqCst) {
                super::commands::reset_not_opened(&purpose, uid);
            }
            return answer;
        }
        if command == "secret-accept" {
            let name = moqui_core::seal::secrets::given_name(request["name"].as_str().unwrap_or_default())
                .map_err(|err| Error::new(err.message()))?
                .to_string();
            self.check_owner()?;
            self.log(true);
            // a server that does not start for a secret its restored database holds from before is helped here
            let yes = request["yes"] == Value::Bool(true);
            let opened = Arc::new(AtomicBool::new(false));
            let (accepted, seen) = (name.clone(), Arc::clone(&opened));
            let answer = super::end_links::with_stopped(&self.runtime, &self.framework, false, move |factory| {
                let keeper = factory
                    .seal_keeper()
                    .ok_or_else(|| Error::new("this runtime has no seal: it keeps no secret"))?;
                seen.store(true, Ordering::SeqCst);
                let agreed = |waiting: &Value| super::client::accept_agreed(waiting, yes);
                super::commands::accept_stopped(&keeper, factory.entity(), &accepted, uid, agreed)
                    .map_err(|err| Error::new(err.message()))
            });
            if answer.is_err() && !opened.load(Ordering::SeqCst) {
                super::commands::accept_not_opened(&name, uid);
            }
            return answer;
        }
        let refused = if !ON_FILES.contains(&command.as_str()) || request["take_shares"] == Value::Bool(true) {
            Some(Error::new(format!(
                "`{}` acts on a running server, and none answers: start it (`moqui` in {}; it waits sealed), then \
                 run this again",
                if request["take_shares"] == Value::Bool(true) {
                    "init --take-shares"
                } else {
                    command.as_str()
                },
                self.runtime.display()
            )))
        } else if WRITES.contains(&command.as_str()) {
            self.check_owner().err()
        } else {
            None
        };
        let line = Zeroizing::new(request.to_string());
        super::client::scrub(&mut request);
        if let Some(refused) = refused {
            return Err(refused);
        }
        if command != "status" {
            self.log(false);
        }
        let mut answer = super::commands::run(&self.keeper, Access::All, uid, &line);
        if answer["ok"] == Value::Bool(true) {
            // open only in this process, which ends now: to a server the seal on disk is closed
            if answer["status"]["state"] == "unsealed" {
                answer["status"]["state"] = Value::from("sealed");
                answer["status"]["reason"] = Value::from(
                    "written with no server running; a server's start waits for its unseal (at its terminal, or \
                     `moqui operator unseal` beside it)",
                );
            }
            Ok(answer)
        } else {
            let error = answer["error"].as_str().unwrap_or("refused").to_string();
            super::client::scrub(&mut answer);
            Err(Error::new(error))
        }
    }

    /// A write by a user other than the owner of the seal's directory would leave a file the server cannot read.
    fn check_owner(&self) -> Result<(), Error> {
        use std::os::unix::fs::MetadataExt as _;
        let dir = self.keeper.path().parent().unwrap_or(&self.runtime);
        let owned = std::fs::metadata(dir)
            .or_else(|_| std::fs::metadata(&self.runtime))
            .map_err(|err| Error::new(format!("could not read {}", dir.display())).with_source(err))?;
        let me = rustix::process::geteuid().as_raw();
        if owned.uid() == me {
            return Ok(());
        }
        let owner = user_name(owned.uid()).unwrap_or_else(|| owned.uid().to_string());
        Err(Error::new(format!(
            "{} belongs to {owner}, not to this user (uid {me}): what is written here would not be the server's to \
             read; run it as that user (`sudo -u {owner} moqui operator ...`)",
            dir.display()
        )))
    }
}

/// Whether a server answers on `socket`: a connection is taken (and dropped, which the server reads as no request).
pub(crate) fn answers(socket: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(socket).is_ok()
}

/// A user's name: its line in `/etc/passwd`.
fn user_name(uid: u32) -> Option<String> {
    let users = std::fs::read_to_string("/etc/passwd").ok()?;
    users.lines().find_map(|line| {
        let mut fields = line.split(':');
        let name = fields.next()?;
        let id: u32 = fields.nth(1)?.parse().ok()?;
        (id == uid).then(|| name.to_string())
    })
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
