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

//! The probe cache and the failure marks (plans/archive/Media.md §2.5 "Files"), kept beside the variants under
//! `media@variant-location` as `<first two>/<key>.json`, each key a variant's (the source's location, its version and
//! what), so a new version starts again and the daily sweep expires them with the variants.
//!
//! - **The probe cache**: what a probe found of a source's version, written when a probe runs ([`super::probe`]: a
//!   preview's, an upload's) and answered again with no job; requests for one being made share its job, as variants'
//!   do, so a preview and its thumbnail asked at once run one probe. `get#CachedProbes` reads it alone and never runs
//!   a job: a folder's listing shows a media file's duration and size only once something probed it.
//! - **A failure mark**: a probe or a variant whose job failed in a way a retry would not mend (`bad_input`,
//!   `unsupported`) is answered that failure again for [`FAILED_FOR`] with no job, so a bad file is not copied and read
//!   again on every open.
//! - **The same file without the `media` feature** (Lite): `get#CachedProbes` answers nothing found, since nothing is
//!   probed there.

use std::collections::BTreeMap;

use moqui_core::entity::EntityFacade;
use moqui_core::extension::RustServiceFn;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value, ValueMap};

#[cfg(feature = "media")]
pub(crate) use with_media::*;

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        register_services,
        ..moqui_core::extension::Extension::EMPTY
    }
}

fn register_services(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, get_cached_probes)?;
    Ok(())
}

/// The most sources one `get#CachedProbes` reads.
const MOST: usize = 2000;

#[cfg(feature = "media")]
mod with_media {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use moqui_lib::object::{is_empty, to_plain_string, Value, ValueMap};

    use moqui_core::entity::fence;

    use super::super::pool::{JobError, Turn};
    use super::super::variant::{variant_base, variant_key, Got, SourceVersion, VariantStore, Variants};
    use super::super::ProbeResult;

    /// What a probe's cache entry is named for, beside the source's location and version: another when a probe says more
    /// than it did (2: the tags of an audio stream; 4: what a browser is asked of a stream, and what one is for) or in other words (3:
    /// the tags by their own names), or says it better (5: the length of a sound whose file does not say it), so what was
    /// kept before is not answered again.
    pub(crate) const WHAT: &str = "probe 5";

    /// How long a lasting failure is answered again with no job.
    pub(crate) const FAILED_FOR: Duration = Duration::from_secs(6 * 3600);

    /// A probe's result as it is kept: the whole answer and its figures, camel case, and whether the helper that made it
    /// tells all a probe has now ([`super::super::jobs::Jobs::probe_told`]).
    pub(crate) fn encode(result: &ProbeResult, whole: bool) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "whole": whole,
            "info": result.info,
            "durationMs": result.duration_ms,
            "hasVideo": result.has_video,
            "hasAudio": result.has_audio,
            "width": result.width,
            "height": result.height,
        }))
        .unwrap_or_default()
    }

    /// A kept probe's result; `None` for what is not one (a file cut short, another kind of file).
    pub(crate) fn decode(bytes: &[u8]) -> Option<ProbeResult> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let fields = json.as_object()?;
        let small = |key: &str| {
            fields
                .get(key)
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
        };
        Some(ProbeResult {
            info: fields.get("info").cloned().unwrap_or(serde_json::Value::Null),
            duration_ms: fields.get("durationMs").and_then(serde_json::Value::as_u64),
            has_video: fields.get("hasVideo")?.as_bool()?,
            has_audio: fields.get("hasAudio")?.as_bool()?,
            width: small("width"),
            height: small("height"),
        })
    }

    /// Whether a kept probe has all a probe tells now.
    fn is_whole(bytes: &[u8]) -> bool {
        serde_json::from_slice::<serde_json::Value>(bytes)
            .is_ok_and(|json| json.get("whole").and_then(serde_json::Value::as_bool) == Some(true))
    }

    /// Where what is made as `what` of `version` is kept under `root` (`media@variant-location`), named with `key`,
    /// without its extension.
    pub(crate) fn base(root: &str, key: &[u8], version: &SourceVersion, what: &str) -> String {
        variant_base(root, &variant_key(key, version, what))
    }

    /// Where the probe of `version` is kept.
    pub(crate) fn location(root: &str, key: &[u8], version: &SourceVersion) -> String {
        format!("{}.json", base(root, key, version, WHAT))
    }

    /// Where the failure mark of what is made as `what` of `version` is kept.
    pub(crate) fn mark_location(root: &str, key: &[u8], version: &SourceVersion, what: &str) -> String {
        format!("{}.json", base(root, key, version, &format!("failed\n{what}")))
    }

    /// The version a listing's row names (`get#CachedProbes`): its location, and its `versionName`, `size` and
    /// `modified` as the resource facade's change says them (a script's numbers may come back as decimals).
    pub(crate) fn version_of_row(row: &ValueMap) -> SourceVersion {
        let text = |name: &str| {
            row.get(name)
                .filter(|value| !is_empty(value))
                .map(to_plain_string)
                .unwrap_or_default()
        };
        let number = |name: &str| -> Option<i64> {
            match row.get(name)? {
                Value::I64(value) => Some(*value),
                #[allow(clippy::cast_possible_truncation)]
                Value::F64(value) if value.fract() == 0.0 => Some(*value as i64),
                other if !is_empty(other) => {
                    let text = to_plain_string(other);
                    let text = text.trim();
                    text.strip_suffix(".0").unwrap_or(text).parse().ok()
                }
                _ => None,
            }
        };
        SourceVersion {
            location: text("location"),
            version: Some(text("versionName")).filter(|version| !version.is_empty()),
            size: number("size").and_then(|size| u64::try_from(size).ok()),
            modified: number("modified"),
        }
    }

    /// Whether a job's failure would fail again on the same file: the helper could not read it (`bad_input`) or
    /// cannot make what was asked (`unsupported`).
    pub(crate) fn lasting(error: &JobError) -> bool {
        matches!(error, JobError::Helper { code, .. } if code == "bad_input" || code == "unsupported")
    }

    /// A failure mark: the helper's code and message, and when, milliseconds since the epoch.
    pub(crate) fn failure_json(error: &JobError, at_ms: i64) -> Vec<u8> {
        let (code, message) = match error {
            JobError::Helper { code, message } => (code.as_str(), message.as_str()),
            _ => ("internal", ""),
        };
        serde_json::to_vec(&serde_json::json!({"code": code, "message": message, "at": at_ms})).unwrap_or_default()
    }

    /// The failure a mark says, when it was made less than `keep` before `now_ms`.
    pub(crate) fn failure_of(bytes: &[u8], now_ms: i64, keep: Duration) -> Option<JobError> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let at = json.get("at")?.as_i64()?;
        let keep = i64::try_from(keep.as_millis()).unwrap_or(i64::MAX);
        if now_ms.saturating_sub(at) >= keep || at > now_ms.saturating_add(60_000) {
            return None;
        }
        Some(JobError::Helper {
            code: json.get("code")?.as_str()?.to_string(),
            message: json
                .get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string(),
        })
    }

    /// Milliseconds since the epoch.
    pub(crate) fn now_ms() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
    }

    /// A local scratch file under `dir` for a kept JSON on its way to the store.
    pub(crate) fn scratch(dir: &Path, name: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        if let Err(error) = std::fs::create_dir_all(dir) {
            tracing::error!("The media job directory {} was not made: {error}", dir.display());
        }
        dir.join(format!(
            "{name}-{}-{}.json",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ))
    }

    /// Stores `bytes` at `location` through `scratch` (removed after).
    fn put_bytes(store: &dyn VariantStore, location: &str, scratch: &Path, bytes: &[u8]) -> Result<(), JobError> {
        let stored = std::fs::write(scratch, bytes)
            .map_err(|error| JobError::Failed(format!("a media cache file was not written: {error}")))
            .and_then(|()| store.put(location, scratch));
        let _ = std::fs::remove_file(scratch);
        stored
    }

    /// The failure kept at `mark` lately, if any (a mark not read is none).
    pub(crate) fn failed_lately(store: &dyn VariantStore, mark: &str, now_ms: i64) -> Option<JobError> {
        let bytes = store.read(mark).ok().flatten()?;
        failure_of(&bytes, now_ms, FAILED_FOR)
    }

    /// `run` behind the failure mark at `mark`: a lasting failure kept less than [`FAILED_FOR`] ago is answered again
    /// with no job; a lasting failure of `run` is kept (a mark not stored is logged, and the failure answered).
    pub(crate) fn marked<T>(
        store: &dyn VariantStore,
        mark: &str,
        scratch: &Path,
        now_ms: i64,
        run: impl FnOnce() -> Result<T, JobError>,
    ) -> Result<T, JobError> {
        if let Some(failed) = failed_lately(store, mark, now_ms) {
            return Err(failed);
        }
        let outcome = run();
        if let Err(error) = &outcome {
            if lasting(error) && !fence::active() {
                if let Err(why) = put_bytes(store, mark, scratch, &failure_json(error, now_ms)) {
                    tracing::error!("A media failure mark was not kept: {why}");
                }
            }
        }
        outcome
    }

    /// The probe kept at `<base>.json`, or made by `probe` and kept there; requests for one being made share its job.
    /// The result, and whether this call ran the probe. `probe` says with its result whether it is whole
    /// ([`encode`]): one of an older helper is kept as what it is, and made again once `tells_more` says that the helper
    /// has been replaced. Where that fails the kept one is answered.
    ///
    /// # Errors
    ///
    /// The probe's, a probe not stored, or a kept one that cannot be read.
    pub(crate) fn cached(
        variants: &Variants,
        base: &str,
        store: &dyn VariantStore,
        scratch: &Path,
        turn: impl Into<Turn>,
        probe: impl Fn() -> Result<(ProbeResult, bool), JobError>,
        tells_more: impl FnOnce() -> bool,
    ) -> Result<(ProbeResult, bool), JobError> {
        // for an agent's read tool, which writes nothing: the kept one, else one that is not kept and that nobody waits for
        if fence::active() {
            let kept = store.read(&format!("{base}.json"))?;
            return match kept.as_deref().and_then(decode) {
                Some(probed) => Ok((probed, false)),
                None => Ok((probe()?.0, true)),
            };
        }
        let mut made = None;
        let make = || {
            let (probed, whole) = probe()?;
            put_bytes(store, &format!("{base}.json"), scratch, &encode(&probed, whole))?;
            Ok(probed)
        };
        let (got, location) = variants.get_or_make(base, &["json"], store, turn, || {
            made = Some(make()?);
            Ok("json".to_string())
        })?;
        if let (Got::Made, Some(probed)) = (got, made) {
            return Ok((probed, true));
        }
        let bytes = store.read(&location)?.ok_or(JobError::NotFound)?;
        let probed =
            decode(&bytes).ok_or_else(|| JobError::Failed("the kept media probe could not be read".to_string()))?;
        if !is_whole(&bytes) && tells_more() {
            match make() {
                Ok(probed) => return Ok((probed, true)),
                Err(error) => tracing::warn!("A media probe of an older helper is not made again: {error}"),
            }
        }
        Ok((probed, false))
    }
}

/// One source's kept probe as the service answers it, or `None`.
#[cfg(feature = "media")]
fn kept(
    factory: &moqui_core::context::ExecutionContextFactory,
    root: &str,
    key: &[u8],
    source: &ValueMap,
) -> Option<Value> {
    let version = version_of_row(source);
    if version.location.is_empty() {
        return None;
    }
    let store = super::resources::ResourceStore { factory };
    let bytes = super::variant::VariantStore::read(&store, &location(root, key, &version)).ok()??;
    let probed = decode(&bytes)?;
    let optional = |value: Option<u64>| {
        value.map_or(Value::Null, |value| {
            Value::I64(i64::try_from(value).unwrap_or(i64::MAX))
        })
    };
    let mut row = ValueMap::default();
    row.insert("durationMs".to_string(), optional(probed.duration_ms));
    row.insert("hasVideo".to_string(), Value::Bool(probed.has_video));
    row.insert("hasAudio".to_string(), Value::Bool(probed.has_audio));
    row.insert("width".to_string(), optional(probed.width.map(u64::from)));
    row.insert("height".to_string(), optional(probed.height.map(u64::from)));
    Some(Value::Map(row))
}

/// `get#CachedProbes`: the kept probe of each source of `sourceList` (its location, versionName, size and modified as
/// the resource facade's change says them), or null; never a job. Only for a caller with authorization disabled, which
/// checked its own access to the sources.
fn get_cached_probes(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let authz_disabled =
        moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::authz_disabled)
            .unwrap_or(false);
    if !authz_disabled {
        return Err(LibError::new(
            "get#CachedProbes is for a caller that checked its access to the sources (authorization disabled)",
        ));
    }
    let listed = match parameters.get("sourceList") {
        Some(Value::List(list)) => list.as_slice(),
        _ => &[],
    };
    if listed.len() > MOST {
        tracing::warn!("get#CachedProbes read the first {MOST} of {} sources", listed.len());
    }
    let sources: Vec<ValueMap> = listed
        .iter()
        .take(MOST)
        .map(|item| match item {
            Value::Map(map) => map.clone(),
            other if !is_empty(other) => {
                let mut map = ValueMap::default();
                map.insert("location".to_string(), Value::string(to_plain_string(other)));
                map
            }
            _ => ValueMap::default(),
        })
        .collect();
    #[cfg(feature = "media")]
    let probes: Vec<Value> = {
        let factory = moqui_core::context::ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory()))
            .ok_or_else(|| LibError::new("a media service needs an execution context"))?;
        let root = super::settings::MediaSettings::current().variant_location;
        let key = super::name_key();
        sources
            .iter()
            .map(|source| kept(&factory, &root, &key, source).unwrap_or(Value::Null))
            .collect()
    };
    #[cfg(not(feature = "media"))]
    let probes: Vec<Value> = sources.iter().map(|_| Value::Null).collect();
    Ok(BTreeMap::from([("probeList".to_string(), Value::List(probes))]))
}

#[cfg(all(test, feature = "media"))]
#[path = "probe_cache_tests.rs"]
mod tests;
