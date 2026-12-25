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

//! The malware scan of a file as it has arrived (`moqui_core::resource::malware`), before a request's worker takes it.

use std::sync::Arc;

use moqui_core::resource::arrival::{Rules, AT_A_TIME};
use moqui_core::resource::malware::{Refusal, Round};
use moqui_core::resource::source::{ByteSource, MemorySource};

/// The bytes to keep of the one file `name` of `owner`, and why it is refused, if it is: by a rule for what arrives or the
/// malware scan. No request worker waits for the scanner.
///
/// # Errors
///
/// As [`arrived`] and [`scanned`].
// SFTP and the PASS authority take one file; a build with neither has only uploads
#[cfg_attr(not(any(feature = "ssh", feature = "edge")), allow(dead_code))]
pub(crate) async fn file(
    owner: &str,
    name: &str,
    bytes: Vec<u8>,
) -> Result<(Vec<u8>, Option<Refusal>), tokio::task::JoinError> {
    let (bytes, refusal) = arrived((bytes, None), |(bytes, refusal), rules| {
        let content: Arc<dyn ByteSource> = Arc::new(MemorySource::new(bytes.clone()));
        match rules.check(&content) {
            Ok(Some(kept)) => *bytes = kept,
            Ok(None) => {}
            Err(why) => *refusal = Some(why),
        }
    })
    .await?;
    if refusal.is_some() {
        return Ok((bytes, refusal));
    }
    let name = name.to_string();
    scanned(owner, (bytes, None), move |(bytes, refusal), round| {
        *refusal = round.scan(&name, bytes.len() as u64, &mut bytes.as_slice()).err();
    })
    .await
}

/// The places of [`arrived`].
static PLACES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(AT_A_TIME);

/// `what` once `hold` has held its files to the deployer's rules for what arrives, on one of tokio's blocking threads, or as it
/// is with no rule on. [`AT_A_TIME`] requests are at it at a time, and the wait for a place holds no thread.
///
/// # Errors
///
/// The check panicked, or the server is stopping.
pub(crate) async fn arrived<T: Send + 'static>(
    mut what: T,
    hold: impl FnOnce(&mut T, Rules) + Send + 'static,
) -> Result<T, tokio::task::JoinError> {
    let Some(rules) = Rules::now() else {
        return Ok(what);
    };
    // the semaphore is never closed; the place goes with the work, which a client that is gone does not end
    let place = PLACES.acquire().await.ok();
    tokio::task::spawn_blocking(move || {
        hold(&mut what, rules);
        drop(place);
        what
    })
    .await
}

/// `what` once `scan` has had the scanner look at its files, or as it is with no scanner set. The wait for a place among
/// the scans holds no thread, and the scan one of tokio's blocking threads: as many at a time as `max-scans` says, so they
/// leave the others to the files being read and written. It ends with the future: when the client is gone, nobody waits.
/// `owner` is whom the places are shared out by.
///
/// # Errors
///
/// The scan panicked, or the server is stopping.
pub(crate) async fn scanned<T: Send + 'static>(
    owner: &str,
    mut what: T,
    scan: impl FnOnce(&mut T, &mut Round) + Send + 'static,
) -> Result<T, tokio::task::JoinError> {
    let Some(mut round) = Round::begin(owner) else {
        return Ok(what);
    };
    let _gone = round.while_here();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let ticket = round.ask(move |place| {
        let _ = tx.send(place);
    });
    // with no place when its time is over, the scan refuses each file at once
    if let Ok(Ok(place)) = tokio::time::timeout(round.left(), rx).await {
        round.placed(place);
    }
    drop(ticket);
    tokio::task::spawn_blocking(move || {
        scan(&mut what, &mut round);
        what
    })
    .await
}
