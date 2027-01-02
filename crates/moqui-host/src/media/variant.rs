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

//! Media variants (plans/archive/Media.md §2.3 `get#MediaVariant`): a file derived from a source resource by a preset (a
//! `web-video` of a `.mov`, a poster, a thumbnail), made once and kept under `media@variant-location` for
//! `media@variant-days`.
//!
//! - **Its name** is a keyed hash (HMAC-SHA-256 with a key of the server's secrets) of the source's location, its
//!   version (the version name, else its size and time) and what is made of it, or in place of the location and version
//!   the content's name, where the caller knows one ([`super::KnownContent`]), so a new version gets a new variant and
//!   the old one ages out, and no one without the key can work out where a file's variant is.
//! - **Its extension** is what the helper made, by its answer or the file's bytes, not what was asked for: a variant is
//!   looked for under each extension its kind may have.
//! - **Stored whole or not at all**: written under a temporary name in its folder (`.part-`, never taken for a variant)
//!   and renamed into place.
//! - **One job a variant**: requests for a variant being made wait for that job rather than starting another, each as long
//!   as it would wait for a helper, and [`MOST_OUTSIDE_OF_USER`] for one user.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use super::pool::{JobError, Turn, MOST_OUTSIDE_OF_USER};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The mark of a variant's temporary name, which no variant's name has.
pub(crate) use super::expire::PART;

/// Where variants are kept: the resource facade, or a test's directory.
pub(crate) trait VariantStore: Send + Sync {
    /// A variant is at `location`.
    fn exists(&self, location: &str) -> Result<bool, JobError>;
    /// Stores `file` at `location`, whole: under a temporary name in its folder, then renamed into place.
    fn put(&self, location: &str, file: &Path) -> Result<(), JobError>;
    /// The bytes of the variant at `location` (a waveform's peaks), none when it is not there.
    fn read(&self, location: &str) -> Result<Option<Vec<u8>>, JobError>;
}

/// A waveform's peaks as kept: `{"durationMs": n, "peaks": [..]}`.
pub(crate) fn peaks_json(peaks: &[u8], duration_ms: u64) -> Vec<u8> {
    serde_json::json!({ "durationMs": duration_ms, "peaks": peaks })
        .to_string()
        .into_bytes()
}

/// The peaks and duration of kept `bytes`; none for bytes that are not peaks.
pub(crate) fn parse_peaks(bytes: &[u8]) -> Option<(Vec<u8>, u64)> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let peaks = value
        .get("peaks")?
        .as_array()?
        .iter()
        .map(|peak| peak.as_u64().and_then(|peak| u8::try_from(peak).ok()))
        .collect::<Option<Vec<u8>>>()?;
    Some((
        peaks,
        value.get("durationMs").and_then(serde_json::Value::as_u64).unwrap_or(0),
    ))
}

/// A waveform's peaks of a source, kept at `<base>.json`: read when kept, else made by `make` (the peaks and the
/// duration), written to `scratch` (a local file removed after) and stored; requests for peaks being made share the
/// job. The peaks, the duration, and whether this call made them.
pub(crate) fn peaks_cached(
    variants: &Variants,
    base: &str,
    store: &dyn VariantStore,
    scratch: &Path,
    turn: impl Into<Turn>,
    make: impl FnOnce() -> Result<(Vec<u8>, u64), JobError>,
) -> Result<(Vec<u8>, u64, bool), JobError> {
    let mut made = None;
    let (got, location) = variants.get_or_make(base, &["json"], store, turn, || {
        let (peaks, duration_ms) = make()?;
        let written = std::fs::write(scratch, peaks_json(&peaks, duration_ms))
            .map_err(|error| JobError::Failed(format!("the media peaks were not written: {error}")))
            .and_then(|()| store.put(&format!("{base}.json"), scratch));
        let _ = std::fs::remove_file(scratch);
        written?;
        made = Some((peaks, duration_ms));
        Ok("json".to_string())
    })?;
    if let (Got::Made, Some((peaks, duration_ms))) = (got, made) {
        return Ok((peaks, duration_ms, true));
    }
    let bytes = store.read(&location)?.ok_or(JobError::NotFound)?;
    let (peaks, duration_ms) =
        parse_peaks(&bytes).ok_or_else(|| JobError::Failed("the kept media peaks could not be read".to_string()))?;
    Ok((peaks, duration_ms, false))
}

/// Stores a variant at `location` whole or not at all: `write` writes it under a temporary name in its folder
/// (`<location>.part-<pid>-<n>`, never a variant's name), `rename` puts that in place; on a failure `delete` removes
/// the temporary name, and a variant another server put in place meanwhile (`exists`) counts as stored.
pub(crate) fn put_whole(
    location: &str,
    write: impl FnOnce(&str) -> Result<(), JobError>,
    rename: impl FnOnce(&str, &str) -> Result<(), JobError>,
    delete: impl FnOnce(&str),
    exists: impl FnOnce(&str) -> bool,
) -> Result<(), JobError> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let part = format!(
        "{location}{PART}{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    );
    let stored = write(&part).and_then(|()| rename(&part, location));
    if stored.is_err() {
        delete(&part);
        if exists(location) {
            return Ok(());
        }
    }
    stored
}

/// What a source is, for its variants' names. By its content's name it has no location, and that name as its version.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SourceVersion {
    pub location: String,
    /// The version name, where the storage keeps versions.
    pub version: Option<String>,
    pub size: Option<u64>,
    /// Milliseconds since the epoch.
    pub modified: Option<i64>,
}

impl SourceVersion {
    /// Whether it is named by its content, wherever that is.
    pub(crate) fn is_by_content(&self) -> bool {
        self.location.is_empty()
    }
}

/// The name of a variant of `source` made as `what` (the preset and its parameters): 40 hex digits of an HMAC-SHA-256
/// keyed by `key`.
pub(crate) fn variant_key(key: &[u8], source: &SourceVersion, what: &str) -> String {
    let mut text = String::new();
    for part in [
        source.location.as_str(),
        source.version.as_deref().unwrap_or(""),
        &source.size.map(|size| size.to_string()).unwrap_or_default(),
        &source.modified.map(|at| at.to_string()).unwrap_or_default(),
        what,
    ] {
        text.push_str(part);
        text.push('\n');
    }
    let tag = aws_lc_rs::hmac::sign(
        &aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, key),
        text.as_bytes(),
    );
    tag.as_ref().iter().take(20).map(|byte| format!("{byte:02x}")).collect()
}

/// The location of the variant `key` under `root`, without its extension: `<root>/<first two>/<key>`.
pub(crate) fn variant_base(root: &str, key: &str) -> String {
    let root = root.trim_end_matches('/');
    let shard = key.get(..2).unwrap_or("00");
    format!("{root}/{shard}/{key}")
}

/// A variant being made, which later requests for it wait on.
#[derive(Default)]
struct Flight {
    outcome: Mutex<Option<Result<String, JobError>>>,
    done: Condvar,
}

/// The variants being made in this process.
#[derive(Default)]
pub(crate) struct Variants {
    flights: Mutex<HashMap<String, Arc<Flight>>>,
    /// How many of each user's requests wait for one of them.
    waiting: Mutex<HashMap<String, usize>>,
}

/// A request of `who` that waits for another's; dropped, it is counted no more.
struct Waits<'a> {
    variants: &'a Variants,
    who: String,
}

impl Drop for Waits<'_> {
    fn drop(&mut self) {
        let mut waiting = lock(&self.variants.waiting);
        if let Some(count) = waiting.get_mut(&self.who) {
            *count -= 1;
            if *count == 0 {
                waiting.remove(&self.who);
            }
        }
    }
}

/// What [`Variants::get_or_make`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Got {
    /// It was there.
    Kept,
    /// This request made it.
    Made,
    /// Another request was making it; this one waited for it.
    Shared,
}

impl Variants {
    /// A job of this process is making the variant at `base`.
    pub(crate) fn making(&self, base: &str) -> bool {
        lock(&self.flights).contains_key(base)
    }

    /// The variant at `base` with one of `extensions`: there already, or made by `make` (which stores it at `base`
    /// with the extension it made and answers that extension), or made by a request already making it, which this one
    /// waits for: at most as long as its `turn` would for a helper, and busy past that, when as many of its user's wait as
    /// may, or when as many requests as may wait so do. What happened, and the variant's location.
    pub(crate) fn get_or_make(
        &self,
        base: &str,
        extensions: &[&str],
        store: &dyn VariantStore,
        turn: impl Into<Turn>,
        make: impl FnOnce() -> Result<String, JobError>,
    ) -> Result<(Got, String), JobError> {
        if let Some(location) = find(base, extensions, store)? {
            return Ok((Got::Kept, location));
        }
        let (flight, mine) = {
            let mut flights = lock(&self.flights);
            match flights.get(base) {
                Some(flight) => (Arc::clone(flight), false),
                None => {
                    let flight = Arc::new(Flight::default());
                    flights.insert(base.to_string(), Arc::clone(&flight));
                    (flight, true)
                }
            }
        };
        if !mine {
            let Turn { wait, who } = turn.into();
            let until = Instant::now() + wait;
            let _counted = who.map(|who| self.waits(who)).transpose()?;
            // as a wait for a helper, it lends a request worker's place
            let outcome = moqui_core::service::outside(|| {
                let mut outcome = lock(&flight.outcome);
                loop {
                    if let Some(outcome) = outcome.as_ref() {
                        return outcome.clone();
                    }
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(JobError::Busy);
                    }
                    outcome = flight
                        .done
                        .wait_timeout(outcome, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            });
            return outcome
                .unwrap_or(Err(JobError::Busy))
                .map(|location| (Got::Shared, location));
        }
        let mut landing = Landing {
            variants: self,
            base,
            flight,
            outcome: None,
        };
        // not made again when a request made it between the look above and the flight
        let outcome = match find(base, extensions, store) {
            Ok(Some(location)) => Ok(location),
            Ok(None) => make().map(|extension| format!("{base}.{extension}")),
            Err(error) => Err(error),
        };
        landing.outcome = Some(outcome.clone());
        drop(landing);
        outcome.map(|location| (Got::Made, location))
    }

    #[cfg(test)]
    pub(crate) fn waiting_of(&self, who: &str) -> usize {
        lock(&self.waiting).get(who).copied().unwrap_or_default()
    }

    /// Counts a wait of `who`, or answers busy when as many of theirs wait as may.
    fn waits(&self, who: String) -> Result<Waits<'_>, JobError> {
        let mut waiting = lock(&self.waiting);
        let count = waiting.entry(who.clone()).or_default();
        if *count >= MOST_OUTSIDE_OF_USER {
            return Err(JobError::Busy);
        }
        *count += 1;
        Ok(Waits { variants: self, who })
    }
}

/// The location of the variant at `base` under the first of `extensions` that is there.
fn find(base: &str, extensions: &[&str], store: &dyn VariantStore) -> Result<Option<String>, JobError> {
    for extension in extensions {
        let location = format!("{base}.{extension}");
        if store.exists(&location)? {
            return Ok(Some(location));
        }
    }
    Ok(None)
}

/// The end of a flight, when its maker returns or unwinds: its waiters are answered, and it is no longer in flight.
struct Landing<'a> {
    variants: &'a Variants,
    base: &'a str,
    flight: Arc<Flight>,
    outcome: Option<Result<String, JobError>>,
}

impl Drop for Landing<'_> {
    fn drop(&mut self) {
        let outcome = self
            .outcome
            .take()
            .unwrap_or_else(|| Err(JobError::Failed("the variant's job stopped".to_string())));
        *lock(&self.flight.outcome) = Some(outcome);
        self.flight.done.notify_all();
        lock(&self.variants.flights).remove(self.base);
    }
}
