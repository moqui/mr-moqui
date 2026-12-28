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

//! The seal of a node that the program that started it opens (plans/archive/Sealed-Secrets.md §3.3): the desktop app's
//! node (crates/moqui-desktop/README.md, "Node modes and lifecycle"). The app runs the node as the person's own user, so
//! the operator socket, whose rule gives the server's own user `status` only, has no operator for it; the app answers
//! the gate instead. It keeps the seal's passphrase in the OS wallet and asks the person only when the wallet cannot
//! answer, and it shows a new seal's recovery shares once, or a new set at the next start when they were not saved. A production node whose seal is still the dev one (a profile
//! made as a dev instance) gets its production seal the same way, by `rekey` off the dev seal; and one opened by its
//! recovery shares is given a new passphrase by `rekey`, so it does not ask for them at every start.
//!
//! In process the app installs its answers as a function ([`install`]), which the boot's gate calls ([`hook`]). A
//! sidecar `moqui` started with [`FLAG`] first gets them over its stdin ([`from_stdin`]): a Unix socket of a
//! `socketpair` the app made, with length-prefixed JSON frames, the node asking ([`Ask`]) and the app answering
//! ([`Answer`], [`answer`]). After the gate the socket stays the node's stdin, as the pipe it otherwise is, and its end
//! stops the node (`moqui_stop_on_stdin_close`). `save-db` and `load-save` after the flag open the seal the same way
//! before they read the cluster's password ([`open_for_tool`]).

use std::sync::{Arc, Mutex};

use moqui_core::context::Error;
use moqui_core::seal::{GateRequest, Init, Keeper, MethodKind, Mode, Rekey, RekeyAuth, Start, UnsealHook, UnsealInput};
#[cfg(any(unix, test))]
use serde_json::{json, Value};
use zeroize::{Zeroize, Zeroizing};

/// The first argument of a sidecar node, or of its `save-db` or `load-save`, whose stdin is the app's socket.
pub const FLAG: &str = "--parent-seal";

/// The longest frame either side sends: a few recovery shares fit many times over.
#[cfg(unix)]
const MAX_FRAME: usize = 64 * 1024;

/// What the node asks the program that started it.
#[derive(Debug, PartialEq, Eq)]
pub enum Ask {
    /// The passphrase that opens the seal, or recovery shares. `create`: the passphrase answered makes the seal, as
    /// there is none yet, or (`dev`) the seal is the dev seal of a production node, which the rekey off it replaces.
    /// `error`: why the last answer did not open it, empty at the first ask.
    Open { create: bool, dev: bool, error: String },
    /// A new passphrase for the seal its recovery shares just opened (the passphrase was lost), which `rekey` wraps the
    /// root key under. `error`: why the last one was not taken. A cancel keeps the old passphrase.
    Rekey { error: String },
    /// The recovery shares the new seal issued, for the person to keep away from this computer; answered [`Answer::Saved`].
    /// They are never shown again.
    Recovery { shares: Vec<String>, threshold: u8 },
    /// The passphrase opened a seal made before: whether its recovery shares were saved then ([`Answer::Saved`]), or the
    /// person never said so and a new set replaces them ([`Answer::NewShares`]), which [`Self::Recovery`] then shows.
    SharesSaved,
    /// The seal is open: the passphrase last answered was right.
    Opened,
}

/// What the program that started the node answers.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Passphrase(String),
    /// Recovery shares, as many as the person has; each opens a part of the seal.
    Shares(Vec<String>),
    /// The recovery shares are kept, or the seal's opening is heard.
    Saved,
    /// The recovery shares of this seal were never said to be saved: make new ones ([`Ask::SharesSaved`]).
    NewShares,
    /// The person closed the prompt, or the app is quitting: the node does not start.
    Cancel,
}

impl Drop for Ask {
    fn drop(&mut self) {
        if let Self::Recovery { shares, .. } = self {
            shares.zeroize();
        }
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        match self {
            Self::Passphrase(passphrase) => passphrase.zeroize(),
            Self::Shares(shares) => shares.zeroize(),
            Self::Saved | Self::NewShares | Self::Cancel => {}
        }
    }
}

/// The answers of the program that started the node: an error only when it cannot be asked (its socket closed).
pub type Parent = Arc<dyn Fn(&Ask) -> Result<Answer, Error> + Send + Sync>;

/// The answers of this process's next boots, when the program that started it opens the seal.
static PARENT: Mutex<Option<Parent>> = Mutex::new(None);

/// Have the boots of this process open the seal by `parent`, or by the operator gate again with `None`. The desktop
/// app sets it before each start of its node in process, so a node started again asks the app as it is now.
pub fn install(parent: Option<Parent>) {
    *moqui_lib::sync::lock(&PARENT) = parent;
}

/// The gate of a boot whose seal [`install`]'s parent opens, when one is installed.
pub(crate) fn hook() -> Option<UnsealHook> {
    let parent = moqui_lib::sync::lock(&PARENT).clone()?;
    Some(Arc::new(move |request: &GateRequest<'_>| {
        let keeper = request.keeper()?;
        match keeper.start(Mode::Operator)? {
            Start::Unsealed => Ok(()),
            Start::Waiting(reason) => {
                tracing::info!("Sealed ({reason}): the app that started this node opens it");
                open(&keeper, &parent)
            }
        }
    }))
}

/// Ask `parent` until the seal of `keeper` is open: a first start makes the passphrase seal with the passphrase it
/// answers and shows the recovery shares; a later one opens it with the passphrase or recovery shares. A wrong answer
/// is asked again with the reason, after the keeper's wait for a wrong entry; only [`Answer::Cancel`] ends it unopened.
///
/// # Errors
///
/// The prompt was closed, or `parent` cannot be asked.
pub(crate) fn open(keeper: &Keeper, parent: &Parent) -> Result<(), Error> {
    let mut error = String::new();
    // the recovery shares given so far, which authorize the rekey to a new passphrase once they open the seal
    let mut given: Vec<Zeroizing<String>> = Vec::new();
    loop {
        let status = keeper.status();
        let dev = status.initialized && status.method == MethodKind::Dev.name();
        let create = !status.initialized || dev;
        let answer = parent(&Ask::Open {
            create,
            dev,
            error: std::mem::take(&mut error),
        })?;
        let made = |issued: Result<moqui_core::seal::Issued, Error>| match issued {
            Ok(issued) => {
                let shares: Vec<String> = issued.recovery_shares.iter().map(|share| share.to_string()).collect();
                keep_shares(keeper, parent, shares)
            }
            Err(err) => Err(err),
        };
        let tried = match &answer {
            Answer::Cancel => return Err(Error::new("the node's seal was not opened: its prompt was closed")),
            Answer::Passphrase(passphrase) if dev => made(keeper.rekey(Rekey {
                auth: RekeyAuth::Dev,
                method: MethodKind::Passphrase,
                passphrase: Some(Zeroizing::new(passphrase.clone())),
            })),
            Answer::Passphrase(passphrase) if create => made(keeper.init(Init {
                method: MethodKind::Passphrase,
                passphrase: Some(Zeroizing::new(passphrase.clone())),
            })),
            Answer::Passphrase(passphrase) => keeper
                .unseal(UnsealInput::Passphrase(Zeroizing::new(passphrase.clone())))
                .map(drop),
            Answer::Shares(_) if create => Err(Error::new(
                "there is no production seal yet to open with recovery shares: choose a passphrase",
            )),
            Answer::Shares(shares) => {
                for share in shares
                    .iter()
                    .map(|share| share.trim())
                    .filter(|share| !share.is_empty())
                {
                    if !given.iter().any(|kept| kept.as_str() == share) {
                        given.push(Zeroizing::new(share.to_string()));
                    }
                }
                recover(keeper, shares)
            }
            Answer::Saved | Answer::NewShares => Err(Error::new("the seal is not open yet")),
        };
        match tried {
            Ok(()) if keeper.is_unsealed() => {
                if matches!(answer, Answer::Shares(_)) && keeper.status().method == MethodKind::Passphrase.name() {
                    new_passphrase(keeper, parent, &given)?;
                }
                if !create && matches!(answer, Answer::Passphrase(_)) {
                    unsaved_shares(keeper, parent)?;
                }
                parent(&Ask::Opened)?;
                return Ok(());
            }
            Ok(()) => {
                let status = keeper.status();
                error = format!(
                    "{} of the {} recovery shares needed are entered",
                    status.entered, status.needed
                );
            }
            // open, but its recovery shares were not kept (the app is quitting): the boot ends
            Err(err) if keeper.is_unsealed() => return Err(err),
            // a wrong entry's wait is in the keeper's own message
            Err(err) => error = err.to_string(),
        }
    }
}

/// After the recovery shares opened a passphrase seal: ask `parent` for a new passphrase and rekey to it, authorized by
/// those `shares`, until one is taken. A cancel keeps the old passphrase: the shares open the seal at the next start
/// again.
fn new_passphrase(keeper: &Keeper, parent: &Parent, shares: &[Zeroizing<String>]) -> Result<(), Error> {
    let mut error = String::new();
    loop {
        let answer = parent(&Ask::Rekey {
            error: std::mem::take(&mut error),
        })?;
        match &answer {
            Answer::Passphrase(passphrase) => {
                let rekeyed = keeper.rekey(Rekey {
                    auth: RekeyAuth::RecoveryShares(shares.to_vec()),
                    method: MethodKind::Passphrase,
                    passphrase: Some(Zeroizing::new(passphrase.clone())),
                });
                match rekeyed {
                    Ok(_) => {
                        tracing::warn!("The node's seal has a new passphrase, its recovery shares having opened it");
                        return Ok(());
                    }
                    Err(err) => error = err.to_string(),
                }
            }
            Answer::Cancel => {
                tracing::warn!(
                    "The node's seal keeps its passphrase, which was lost: its recovery shares open it at each start"
                );
                return Ok(());
            }
            _ => error = "a new passphrase is asked for".to_string(),
        }
    }
}

/// After the passphrase opened a seal made before: when `parent` says its recovery shares were never saved (the app was quit
/// while they were shown), make a new set in their place and show it. A set that cannot be made leaves the old one, and
/// the boot goes on: it is asked again at the next start.
fn unsaved_shares(keeper: &Keeper, parent: &Parent) -> Result<(), Error> {
    if parent(&Ask::SharesSaved)? != Answer::NewShares {
        return Ok(());
    }
    let made = keeper
        .prepare_recovery_shares()
        .and_then(|(prepared, shares)| keeper.commit_recovery_shares(prepared).map(|()| shares));
    match made {
        Ok(shares) => keep_shares(keeper, parent, shares.iter().map(|share| share.to_string()).collect()),
        Err(err) => {
            tracing::error!("No new recovery shares in place of those never saved: {err}");
            Ok(())
        }
    }
}

/// Show the new seal's recovery shares until `parent` says they are kept. A cancel ends the boot: the seal is made and
/// the passphrase opens it, but the shares are gone.
fn keep_shares(keeper: &Keeper, parent: &Parent, shares: Vec<String>) -> Result<(), Error> {
    let ask = Ask::Recovery {
        shares,
        threshold: keeper.conf().threshold,
    };
    loop {
        match parent(&ask)? {
            Answer::Saved => return Ok(()),
            Answer::Cancel => {
                tracing::error!(
                    "The recovery shares of this node's new seal were not saved, and are not shown again: its \
                     passphrase still opens it"
                );
                return Err(Error::new("the recovery shares were not saved"));
            }
            _ => {}
        }
    }
}

/// Enter `shares` (blank ones passed over) until the seal opens.
fn recover(keeper: &Keeper, shares: &[String]) -> Result<(), Error> {
    for share in shares
        .iter()
        .map(|share| share.trim())
        .filter(|share| !share.is_empty())
    {
        keeper.unseal(UnsealInput::Recovery(Zeroizing::new(share.to_string())))?;
        if keeper.is_unsealed() {
            break;
        }
    }
    Ok(())
}

/// Open the seal of `runtime_dir` for `save-db` or `load-save` after [`FLAG`], by the answers [`from_stdin`] installed,
/// then say [`Ask::Opened`], also when no answer was needed, so the app knows the next bytes on the socket are the
/// command's own stdin (a restore's key). A runtime with no seal is left alone: a tool never makes one.
///
/// # Errors
///
/// No answers are installed, the seal cannot be read, or it was not opened.
#[cfg(unix)]
pub(crate) fn open_for_tool(runtime_dir: &std::path::Path) -> Result<(), Error> {
    use moqui_core::seal::{file, keeper_for, SealConf};
    let parent = moqui_lib::sync::lock(&PARENT)
        .clone()
        .ok_or_else(|| Error::new(format!("{FLAG}: no socket to the app")))?;
    if file::path_in(runtime_dir).exists() {
        moqui_core::seal::memory::harden_process();
        let purpose = moqui_core::context::conf_env::instance_purpose();
        let keeper = keeper_for(runtime_dir, SealConf::with_purpose(&purpose))?;
        if let Start::Waiting(_) = keeper.start(Mode::Operator)? {
            // a backup never makes the node's production seal: its start does
            if keeper.status().method == MethodKind::Dev.name() {
                return Err(Error::new(
                    "the node's seal is still the dev seal of a production node: start the node, which makes its \
                     production seal, then back it up",
                ));
            }
            return open(&keeper, &for_tool(&parent));
        }
    }
    parent(&Ask::Opened).map(drop)
}

/// The answers of `parent` for a tool, which may run beside the node that holds the seal: no new passphrase after the
/// recovery shares, which would change the seal's file under that node. The node's next start asks for one.
#[cfg(any(unix, test))]
fn for_tool(parent: &Parent) -> Parent {
    let parent = Arc::clone(parent);
    Arc::new(move |ask: &Ask| match ask {
        Ask::Rekey { .. } => Ok(Answer::Cancel),
        ask => parent(ask),
    })
}

#[cfg(any(unix, test))]
fn ask_value(ask: &Ask) -> Value {
    match ask {
        Ask::Open { create, dev, error } => json!({"ask": "open", "create": create, "dev": dev, "error": error}),
        Ask::Rekey { error } => json!({"ask": "rekey", "error": error}),
        Ask::Recovery { shares, threshold } => json!({"ask": "recovery", "shares": shares, "threshold": threshold}),
        Ask::SharesSaved => json!({"ask": "sharesSaved"}),
        Ask::Opened => json!({"ask": "opened"}),
    }
}

#[cfg(any(unix, test))]
fn ask_of(value: &Value) -> Option<Ask> {
    match value.get("ask")?.as_str()? {
        "open" => Some(Ask::Open {
            create: value.get("create")?.as_bool()?,
            dev: value.get("dev")?.as_bool()?,
            error: value.get("error")?.as_str()?.to_string(),
        }),
        "rekey" => Some(Ask::Rekey {
            error: value.get("error")?.as_str()?.to_string(),
        }),
        "recovery" => Some(Ask::Recovery {
            shares: strings(value.get("shares")?)?,
            threshold: u8::try_from(value.get("threshold")?.as_u64()?).ok()?,
        }),
        "sharesSaved" => Some(Ask::SharesSaved),
        "opened" => Some(Ask::Opened),
        _ => None,
    }
}

#[cfg(any(unix, test))]
fn answer_value(answer: &Answer) -> Value {
    match answer {
        Answer::Passphrase(passphrase) => json!({"answer": "passphrase", "passphrase": passphrase}),
        Answer::Shares(shares) => json!({"answer": "shares", "shares": shares}),
        Answer::Saved => json!({"answer": "saved"}),
        Answer::NewShares => json!({"answer": "newShares"}),
        Answer::Cancel => json!({"answer": "cancel"}),
    }
}

#[cfg(any(unix, test))]
fn answer_of(value: &Value) -> Option<Answer> {
    match value.get("answer")?.as_str()? {
        "passphrase" => Some(Answer::Passphrase(value.get("passphrase")?.as_str()?.to_string())),
        "shares" => Some(Answer::Shares(strings(value.get("shares")?)?)),
        "saved" => Some(Answer::Saved),
        "newShares" => Some(Answer::NewShares),
        "cancel" => Some(Answer::Cancel),
        _ => None,
    }
}

#[cfg(any(unix, test))]
fn strings(value: &Value) -> Option<Vec<String>> {
    value
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_string))
        .collect()
}

/// One frame's bytes: its JSON with the secrets it holds, zeroed when dropped. The `Value` itself is not, so it is
/// made and read only here, for as long as the frame takes.
#[cfg(unix)]
fn encode(value: &Value) -> Result<Zeroizing<Vec<u8>>, Error> {
    serde_json::to_vec(value)
        .map(Zeroizing::new)
        .map_err(|err| Error::new(format!("the seal's frame did not encode: {err}")))
}

#[cfg(unix)]
fn decode(bytes: &[u8]) -> Option<Value> {
    serde_json::from_slice(bytes).ok()
}

#[cfg(unix)]
mod socket {
    use std::io::{Read, Write};
    use std::os::fd::{AsFd as _, OwnedFd};
    use std::os::unix::net::UnixStream;
    use std::sync::{Arc, Mutex};

    use moqui_core::context::Error;
    use zeroize::Zeroizing;

    use super::{answer_of, answer_value, ask_of, ask_value, decode, encode, install, Answer, Ask, MAX_FRAME};

    pub(super) fn read_frame(socket: &mut impl Read) -> std::io::Result<Zeroizing<Vec<u8>>> {
        let mut len = [0_u8; 4];
        socket.read_exact(&mut len)?;
        let len = usize::try_from(u32::from_be_bytes(len)).unwrap_or(usize::MAX);
        if len > MAX_FRAME {
            return Err(std::io::Error::other("a seal frame over 64 KiB"));
        }
        let mut body = Zeroizing::new(vec![0_u8; len]);
        socket.read_exact(&mut body)?;
        Ok(body)
    }

    pub(super) fn write_frame(socket: &mut impl Write, data: &[u8]) -> std::io::Result<()> {
        let len = u32::try_from(data.len())
            .ok()
            .filter(|len| *len as usize <= MAX_FRAME)
            .ok_or_else(|| std::io::Error::other("a seal frame over 64 KiB"))?;
        socket.write_all(&len.to_be_bytes())?;
        socket.write_all(data)?;
        socket.flush()
    }

    /// Install the answers of the app over this process's stdin, the app's end of a `socketpair` ([`super::FLAG`]).
    /// The socket is a copy of stdin, which stays open: its end later stops the node.
    ///
    /// # Errors
    ///
    /// Stdin is not a socket (the flag given by hand, with a terminal or a pipe).
    pub fn from_stdin() -> Result<(), Error> {
        let fd: OwnedFd = std::io::stdin()
            .as_fd()
            .try_clone_to_owned()
            .map_err(|err| Error::new(format!("{}: stdin: {err}", super::FLAG)))?;
        let socket = UnixStream::from(fd);
        socket
            .peer_addr()
            .map_err(|_| Error::new(format!("{}: stdin is not the app's socket", super::FLAG)))?;
        let socket = Mutex::new(socket);
        install(Some(Arc::new(move |ask: &Ask| {
            let mut socket = moqui_lib::sync::lock(&socket);
            write_frame(&mut *socket, &encode(&ask_value(ask))?)
                .map_err(|err| Error::new(format!("the app's socket: {err}")))?;
            let frame =
                read_frame(&mut *socket).map_err(|_| Error::new("the app that started this node closed its socket"))?;
            decode(&frame)
                .as_ref()
                .and_then(answer_of)
                .ok_or_else(|| Error::new("the app's answer is not one"))
        })));
        Ok(())
    }

    /// The app's side: answer the node's asks on `socket` with `parent` until the node closes it, or, with
    /// `until_opened`, until the seal is open (`save-db`'s and `load-save`'s, whose stdin follows).
    ///
    /// # Errors
    ///
    /// The socket fails, or an ask is not one.
    pub fn answer(socket: &mut UnixStream, until_opened: bool, parent: &dyn Fn(&Ask) -> Answer) -> Result<(), Error> {
        loop {
            let frame = match read_frame(socket) {
                Ok(frame) => frame,
                Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
                Err(err) => return Err(Error::new(format!("the node's seal socket: {err}"))),
            };
            let ask = decode(&frame)
                .as_ref()
                .and_then(ask_of)
                .ok_or_else(|| Error::new("the node's ask is not one"))?;
            let answer = parent(&ask);
            let bytes: Zeroizing<Vec<u8>> = encode(&answer_value(&answer))?;
            write_frame(socket, &bytes).map_err(|err| Error::new(format!("the node's seal socket: {err}")))?;
            if until_opened && ask == Ask::Opened {
                return Ok(());
            }
        }
    }
}

#[cfg(unix)]
pub use socket::{answer, from_stdin};

#[cfg(test)]
#[path = "parent_seal_tests.rs"]
mod tests;
