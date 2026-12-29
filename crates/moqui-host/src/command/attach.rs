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

//! `attach <id>` at the SSH prompt (plans/archive/Terminal-Fancy.md §15): the prompt's stream becomes the client of one
//! of the user's kept sessions, as a page's socket on `/termws?session=` is, until Ctrl+\ detaches it, the session ends
//! or another window takes it. The session goes on after a detach. A command line or a host session asks what attaching
//! to it from the browser asks (§8.2), by the SSH peer's address. Over SSH only: in the browser the Terminal's session
//! list does this, and a command line attached inside its own stream would feed itself.

use std::sync::{Arc, Weak};

use moqui_core::context::ExecutionContextFactory;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::host::HostAccess;
use crate::term::access;
use crate::term::record::Copies;
use crate::term::registry::Registry;
use crate::term::session::{Kind, Out, Session};

/// The key that detaches (Ctrl+\, as in dtach and abduco). Ctrl+Q is the apps' own quit, and ssh takes `~.` itself.
const DETACH: u8 = 0x1c;

/// What a session may have left on in the user's terminal, put back as the prompt's: the main screen, the cursor
/// shown, no mouse reports, normal cursor keys and keypad.
const RESET_MODES: &[u8] = b"\x1b[?1049l\x1b[?25h\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?1l\x1b>";

/// The user's session that `id` names: the whole id, or the start of one id only. `Err` says why there is none.
pub(super) fn find(factory: &Arc<ExecutionContextFactory>, id: &str, user_id: &str) -> Result<Arc<Session>, String> {
    let registry = Registry::of(factory);
    if let Some(session) = registry.find(id, user_id) {
        return Ok(session);
    }
    let mut starting: Vec<Arc<Session>> = registry
        .list(user_id)
        .into_iter()
        .filter(|session| !id.is_empty() && session.id.starts_with(id))
        .collect();
    match starting.len() {
        1 => Ok(starting.remove(0)),
        0 => Err(format!("no such session {id}; sessions lists them")),
        _ => Err(format!("{id} starts more than one session; type more of it")),
    }
}

/// The ids `attach` completes.
pub(crate) fn session_ids(factory: &Weak<ExecutionContextFactory>, user: &super::PromptUser) -> Vec<String> {
    factory
        .upgrade()
        .map(|factory| {
            Registry::of(&factory)
                .list(user.user_id())
                .iter()
                .map(|session| session.id.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Whether the user may attach to a session of `kind` from where the prompt was opened: run on the pool as the user.
pub(super) async fn may_attach(access: &HostAccess, kind: Kind) -> Result<(), String> {
    may_join(access, kind, false).await
}

/// [`may_attach`], for a window that only watches when `viewer`: the place, the switch and a recent sign-in, but not
/// the kind's own permission, which is for typing (plans/archive/Terminal-Fancy2.md D3). An account from outside is
/// refused either way, as in the browser.
pub(super) async fn may_join(access: &HostAccess, kind: Kind, viewer: bool) -> Result<(), String> {
    if crate::term::refused_to(&access.factory, access.user.user_id()).await {
        return Err(crate::term::NOT_OPEN.to_string());
    }
    if kind == Kind::Apps {
        return Ok(());
    }
    let user = access.user.clone();
    let facts = access.facts.clone();
    let signed_in = access.signed_in;
    let checked = crate::worker::on_pool(&access.factory, move |factory| {
        user.log_in()?;
        let permitted = |permission: &str| viewer || moqui_core::user::has_permission(permission).unwrap_or(false);
        // the SSH sign-in is the recent one while it is recent, as for `sh` (SEC-FIL-97)
        let recent = |millis: i64| crate::command::host::signed_in_within(signed_in, millis);
        Ok(access::check(
            access::Switches::of(factory),
            kind,
            &facts,
            &permitted,
            &recent,
        ))
    })
    .await;
    match checked {
        Ok(Ok(())) => Ok(()),
        Ok(Err(refusal)) => Err(refusal.message().to_string()),
        Err(err) => Err(err.message().to_string()),
    }
}

/// `attach [--view] <id>`: the stream is the session's client until a detach, or its end; another window taking it
/// leaves it watching. With `--view`, or for a session shared with the user that does not let them type, it watches:
/// what is typed is dropped but Ctrl+\\. Returns what the prompt prints after.
pub(crate) async fn run<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut S,
    access: &mut HostAccess,
    id: &str,
) -> String {
    if !access.facts.ssh {
        return "attach: over SSH only; the Terminal's session list shows a session here".to_string();
    }
    let (mut viewer, id) = match id.strip_prefix("--view") {
        Some(rest) => (true, rest.trim()),
        None => (false, id),
    };
    if id.is_empty() {
        return "attach: which session? sessions lists them".to_string();
    }
    let user_id = access.user.user_id().to_string();
    let Some(factory) = access.factory.upgrade() else {
        return String::new();
    };
    // a session the holder kept from the server before is found once it is taken back
    if Registry::of(&factory).find(id, &user_id).is_none() {
        crate::term::held::Holder::of(&factory)
            .adopt(Arc::downgrade(&factory))
            .await;
    }
    let kept = match find(&factory, id, &user_id) {
        Ok(kept) => kept,
        Err(reason) => match Registry::of(&factory).find_for(id, &user_id) {
            // a session shared with the user, by its whole id
            Some((shared, write)) => {
                viewer |= !write;
                shared
            }
            None => return format!("attach: {reason}"),
        },
    };
    drop(factory);
    if viewer && kept.kind == Kind::Apps {
        return "attach: an apps session cannot be watched".to_string();
    }
    if let Err(reason) = may_join(access, kept.kind, viewer).await {
        tracing::info!(
            "attach {} by {} over SSH refused: {reason}",
            kept.id,
            access.user.username
        );
        return format!("attach: {reason}");
    }
    let (cols, rows) = *access.size.borrow_and_update();
    let joining = crate::term::session::Joining {
        observe: viewer,
        user: crate::term::session::Account {
            id: user_id.clone(),
            name: access.user.username.clone(),
            scope: access.user.scope().map(str::to_string),
        },
        max_history: None,
    };
    let Some(attached) = kept.attach_as(None, cols, rows, joining).await else {
        return format!("attach: {} has ended", kept.id);
    };
    tracing::info!("{} attached {} over SSH", access.user.username, kept.id);
    let client = attached.client;
    let mut viewer = attached.viewer;
    let mut out = attached.out;
    // how far this client has drawn, from the session's count at the attach: acknowledged so it is never paused
    let mut drawn: u64 = 0;
    let mut ended: Option<String> = None;
    let mut reason = String::new();
    let mut detached = false;
    let mut from_stream = [0u8; 4096];
    let mut sizing = true;
    // a window that watches keeps its user's clipboard: what the program copies is the typing window's
    let mut copies = Copies::default();
    let mut check = tokio::time::interval(crate::recheck::every());
    check.tick().await;
    loop {
        tokio::select! {
            // as the browser's window is asked (`termws`): one that only watches needs no permission of the kind
            _ = check.tick() => {
                if crate::term::now_outside(&access.factory, access.user.user_id()).await {
                    tracing::info!("attach {} by {}: detached, their account is one from outside now", kept.id, access.user.username);
                    reason = crate::term::NOT_OPEN.to_string();
                    break;
                }
                if !viewer && kept.kind != Kind::Apps && !super::host::still_allowed(access, kept.kind).await {
                    tracing::info!("attach {} by {}: detached, they may no longer open it", kept.id, access.user.username);
                    reason = access::Refusal::NotAvailable.message().to_string();
                    break;
                }
            }
            next = out.recv() => match next {
                Some(Out::Bytes(bytes)) => {
                    let written = if viewer {
                        stream.write_all(&copies.without(&bytes)).await
                    } else {
                        stream.write_all(&bytes).await
                    };
                    if written.is_err() {
                        break;
                    }
                    drawn += bytes.len() as u64;
                    kept.ack(client, drawn).await;
                }
                Some(Out::Text(text)) => {
                    let Ok(message) = serde_json::from_str::<serde_json::Value>(&text) else {
                        continue;
                    };
                    match message["type"].as_str() {
                        Some("attached") => drawn = message["from"].as_u64().unwrap_or(0),
                        Some("ended") => ended = Some(message["status"].to_string()),
                        _ => {}
                    }
                }
                Some(Out::Close(why)) => {
                    reason = why;
                    break;
                }
                // another window took it, or it is shared to watch now: this one watches on, and Ctrl+\\ still detaches
                Some(Out::Watch(_)) => viewer = true,
                None => {
                    reason = "the window fell behind".to_string();
                    break;
                }
            },
            read = stream.read(&mut from_stream) => match read {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let typed = &from_stream[..read];
                    let (before, detach) = match typed.iter().position(|byte| *byte == DETACH) {
                        Some(at) => (&typed[..at], true),
                        None => (typed, false),
                    };
                    if !before.is_empty() && !viewer {
                        // the program no longer reads: its end comes through `out`
                        let _ = kept.write(&user_id, before.to_vec()).await;
                    }
                    if detach {
                        detached = true;
                        break;
                    }
                }
            },
            changed = access.size.changed(), if sizing => {
                if changed.is_ok() {
                    let (cols, rows) = *access.size.borrow_and_update();
                    // a watcher's size is not the session's: the pump takes only the typing window's
                    kept.resize(client, cols, rows).await;
                } else {
                    sizing = false;
                }
            }
        }
    }
    kept.detach(client).await;
    let _ = stream.write_all(RESET_MODES).await;
    if detached {
        format!("\ndetached; attach {} to come back", kept.id)
    } else if let Some(status) = ended {
        format!("\n{} ended ({status})", kept.id)
    } else if reason.is_empty() {
        String::new()
    } else {
        format!("\n{}: {reason}", kept.id)
    }
}
