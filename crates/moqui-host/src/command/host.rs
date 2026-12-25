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

//! `sh [profile]`, `profiles` and `sessions` at the `moqui>` prompt (plans/archive/Terminal-Fancy.md §6): a program on
//! the server's operating system run on the prompt's own stream until it ends, then the prompt again. It takes
//! `TERMINAL_HOST` beside the prompt's `SSH_SHELL`, a dev instance and the rule of §8.2: in the browser by where the
//! command line was opened from, over SSH by the peer's address. Each run is an audit row and counts toward the host
//! limits.

use std::sync::Weak;

use moqui_core::context::{Error as CoreError, ExecutionContextFactory};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;

use crate::term::access::{self, Facts};
use crate::term::host::{self, Launch, Profile};
use crate::term::session::Kind;

/// What `sh` needs from the prompt's transport.
pub(crate) struct HostAccess {
    pub factory: Weak<ExecutionContextFactory>,
    pub user: super::PromptUser,
    /// The window's size, as it changes.
    pub size: watch::Receiver<(u16, u16)>,
    /// Where the prompt was opened from.
    pub facts: Facts,
    /// The id the program's environment names (`MOQUI_TERMINAL_SESSION`): the command line's.
    pub session_id: String,
    /// When the prompt's user signed in, held to the recent sign-in rule when `sh` or `attach` is typed: an SSH
    /// connection's login (SEC-FIL-97). None for the browser's command line, whose opening was asked it.
    pub signed_in: Option<std::time::Instant>,
}

/// Whether a prompt's sign-in at `signed_in` is within `millis` ([`HostAccess::signed_in`]; none: as recent).
pub(crate) fn signed_in_within(signed_in: Option<std::time::Instant>, millis: i64) -> bool {
    let within = std::time::Duration::from_millis(u64::try_from(millis).unwrap_or(0));
    signed_in.is_none_or(|at| at.elapsed() < within)
}

/// The profiles this user may run, or why `sh` is not available: run on the pool as the user.
async fn allowed_profiles(access: &HostAccess) -> Result<Vec<Profile>, String> {
    let user = access.user.clone();
    let facts = access.facts.clone();
    let signed_in = access.signed_in;
    let checked = crate::worker::on_pool(&access.factory, move |factory| {
        user.log_in()?;
        let permitted = |permission: &str| moqui_core::user::has_permission(permission).unwrap_or(false);
        // the prompt's own sign-in or attach was the recent one, an SSH login while it is recent (SEC-FIL-97)
        let recent = |millis: i64| signed_in_within(signed_in, millis);
        if let Err(refusal) = access::check(access::Switches::of(factory), Kind::Host, &facts, &permitted, &recent) {
            return Ok(Err(refusal));
        }
        let own = moqui_core::user::get_preference(host::PROFILES_PREFERENCE)
            .ok()
            .flatten();
        Ok(Ok(host::available(&factory.conf_text(), own.as_deref())))
    })
    .await;
    match checked {
        Ok(Ok(profiles)) => Ok(profiles),
        Ok(Err(refusal)) => Err(refusal.message().to_string()),
        Err(err) => Err(err.message().to_string()),
    }
}

/// Whether the user may go on with a program `sh` runs ([`access::still_open_to`]), over SSH too, where nothing else asks
/// while it runs. A busy pool or a failed read changes nothing.
async fn still_allowed(access: &HostAccess) -> bool {
    let user_id = access.user.user_id().to_string();
    crate::worker::on_pool(&access.factory, move |factory| {
        access::still_open_to(factory, Kind::Host, &user_id)
    })
    .await
    .unwrap_or(true)
}

/// `profiles`: the programs `sh` runs.
pub(crate) async fn profiles(access: &HostAccess) -> String {
    match allowed_profiles(access).await {
        Ok(profiles) => profiles
            .iter()
            .map(|profile| {
                let program = profile
                    .command
                    .clone()
                    .unwrap_or_else(|| "your login shell".to_string());
                format!("{:<16} {} ({program})", profile.name, profile.title)
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Err(reason) => format!("profiles: {reason}"),
    }
}

/// The profile names `sh` completes.
pub(crate) async fn profile_names(access: &HostAccess) -> Vec<String> {
    allowed_profiles(access)
        .await
        .map(|profiles| profiles.into_iter().map(|profile| profile.name).collect())
        .unwrap_or_default()
}

/// The id of the prompt's account, signing it in when nothing at the prompt has yet; empty when it cannot sign in.
pub(super) async fn account_id(factory: &Weak<ExecutionContextFactory>, user: &super::PromptUser) -> String {
    if user.user_id().is_empty() {
        let signing_in = user.clone();
        if let Err(err) = crate::worker::on_pool(factory, move |_| signing_in.log_in()).await {
            tracing::info!("the prompt of {}: {}", user.username, err.message());
        }
    }
    user.user_id().to_string()
}

/// `sessions`: the user's kept terminal sessions.
pub(crate) async fn sessions(factory: &Weak<ExecutionContextFactory>, user: &super::PromptUser) -> String {
    let user_id = account_id(factory, user).await;
    let Some(factory) = factory.upgrade() else {
        return String::new();
    };
    let listed = crate::term::registry::Registry::of(&factory).list(&user_id);
    if listed.is_empty() {
        return "no sessions".to_string();
    }
    listed
        .iter()
        .map(|session| {
            let info = session.info();
            let state = match &info.ended {
                Some((status, _)) => format!("ended {status}"),
                None if info.attached => "shown".to_string(),
                None => "running".to_string(),
            };
            format!(
                "{}  {:<8} {:<10} {}",
                session.id,
                session.kind.as_str(),
                state,
                info.title
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `sh [profile]`: run the program on `stream` until it ends. Returns its exit status, after a line of why when it
/// could not start.
pub(crate) async fn run<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut S,
    access: &mut HostAccess,
    name: &str,
    newline: &str,
) -> u32 {
    let name = if name.is_empty() { host::SHELL_PROFILE } else { name };
    let refused = |message: String| format!("sh: {message}{newline}");
    let profiles = match allowed_profiles(access).await {
        Ok(profiles) => profiles,
        Err(reason) => {
            let _ = stream.write_all(refused(reason).as_bytes()).await;
            return 1;
        }
    };
    let Some(profile) = profiles.into_iter().find(|profile| profile.name == name) else {
        let _ = stream
            .write_all(refused(format!("no profile {name}; profiles lists them")).as_bytes())
            .await;
        return 1;
    };
    let Some(factory) = access.factory.upgrade() else {
        return 1;
    };
    let slot = match host::HostSessions::of(&factory).take(&access.user.username) {
        Ok(slot) => slot,
        Err(reason) => {
            let _ = stream.write_all(refused(reason).as_bytes()).await;
            return 1;
        }
    };
    // as the user's own OS account, when the conf says so (plans/archive/Terminal-Fancy2.md §4.6)
    let username = access.user.username.clone();
    let run_as = crate::worker::on_pool(&access.factory, move |factory| Ok(host::run_as_for(factory, &username))).await;
    let run_as = match run_as {
        Ok(Ok(run_as)) => run_as,
        Ok(Err(_)) => {
            let _ = stream
                .write_all(
                    refused("no operating system account is set up for you on this server".to_string()).as_bytes(),
                )
                .await;
            return 1;
        }
        Err(err) => {
            let _ = stream.write_all(refused(err.message().to_string()).as_bytes()).await;
            return 1;
        }
    };
    let size = *access.size.borrow_and_update();
    let launch = Launch::of(
        &factory,
        &profile,
        &access.session_id,
        &access.user.username,
        None,
        false,
        size,
        run_as,
    );
    let program = match launch.start() {
        Ok(program) => program,
        Err(err) => {
            let message = format!("{} did not start: {err}", launch.command_line());
            let _ = stream.write_all(refused(message).as_bytes()).await;
            return 1;
        }
    };
    let audit_id = crate::term::registry::new_id().unwrap_or_default();
    record(
        &access.factory,
        &access.user,
        &audit_id,
        &profile,
        &launch,
        &access.facts,
    )
    .await;
    tracing::info!(
        "sh {} for {} at the prompt: {}",
        profile.name,
        access.user.username,
        launch.command_line()
    );
    let crate::term::session::Program {
        mut output,
        mut input,
        mut resize,
        hang_up,
        kill,
        ended,
        ..
    } = program;
    let mut program_ended = false;
    let mut from_stream = [0u8; 4096];
    let mut from_program = [0u8; 16 * 1024];
    let mut sizing = true;
    let mut check = tokio::time::interval(crate::recheck::every());
    check.tick().await;
    loop {
        tokio::select! {
            _ = check.tick() => {
                if !still_allowed(access).await {
                    tracing::info!("sh {} for {}: ended, they may no longer run it", profile.name, access.user.username);
                    let why = access::Refusal::NotAvailable.message().to_string();
                    let _ = stream.write_all(format!("{newline}{}", refused(why)).as_bytes()).await;
                    break;
                }
            }
            read = output.read(&mut from_program) => match read {
                Ok(0) | Err(_) => {
                    program_ended = true;
                    break;
                }
                Ok(read) => {
                    if stream.write_all(&from_program[..read]).await.is_err() {
                        break;
                    }
                }
            },
            read = stream.read(&mut from_stream) => match read {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    if input.write_all(&from_stream[..read]).await.is_err() {
                        break;
                    }
                }
            },
            changed = access.size.changed(), if sizing => {
                if changed.is_ok() {
                    let (cols, rows) = *access.size.borrow_and_update();
                    resize(cols, rows);
                } else {
                    sizing = false;
                }
            }
        }
    }
    drop(input);
    // the prompt's stream closed under it (its session ended), or its user may no longer run it: the program is asked to
    // end, then made to
    if !program_ended {
        if let Some(hang_up) = hang_up {
            hang_up();
        }
    }
    let mut ended = ended;
    let ended = match tokio::time::timeout(std::time::Duration::from_secs(5), &mut ended).await {
        Ok(ended) => ended,
        Err(_) => {
            if let Some(kill) = kill {
                kill();
            }
            ended.await
        }
    };
    drop(slot);
    crate::term::audit::on_end(access.factory.clone(), audit_id)(ended.status, "the program ended".to_string());
    ended.status
}

/// The audit row of a run, as the user.
async fn record(
    factory: &Weak<ExecutionContextFactory>,
    user: &super::PromptUser,
    id: &str,
    profile: &Profile,
    launch: &Launch,
    facts: &Facts,
) {
    let (user, id, profile_name, command_line) = (
        user.clone(),
        id.to_string(),
        profile.name.clone(),
        launch.command_line(),
    );
    let directory = launch.directory.to_string_lossy().into_owned();
    let facts = facts.clone();
    let recorded = crate::worker::on_pool(factory, move |_| {
        user.log_in()?;
        crate::term::audit::record_open(&crate::term::audit::Opened {
            id: &id,
            username: &user.username,
            kind: Kind::Host,
            profile: &profile_name,
            command_line: &command_line,
            directory: &directory,
            facts: &facts,
        });
        Ok::<(), CoreError>(())
    })
    .await;
    if let Err(err) = recorded {
        tracing::error!("the audit row of sh was not written: {}", err.message());
    }
}

#[cfg(test)]
mod tests {
    use super::signed_in_within;
    use std::time::{Duration, Instant};

    /// SEC-FIL-97: an SSH login stands for a recent sign-in only while it is within the rule's minutes; the browser's
    /// command line (no login time) was asked when it opened.
    #[test]
    fn an_ssh_login_is_recent_only_within_the_rule() {
        let an_hour_ago = Instant::now().checked_sub(Duration::from_secs(3600));
        assert!(signed_in_within(Some(Instant::now()), 60_000));
        if let Some(at) = an_hour_ago {
            assert!(!signed_in_within(Some(at), 60 * 60_000 - 1000));
        }
        assert!(signed_in_within(None, 0));
    }
}
