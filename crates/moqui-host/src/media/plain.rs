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

//! Copies of videos and sound without their metadata (`copy#MediaWithoutMetadata`; docs/interfaces/Media-Helper.md, "A copy
//! without metadata"), for who may play a file and not see where it was made: the helper's `strip` job, made when one is first
//! asked for and kept in a store of its own.
//!
//! - **Never made in the request.** A copy of a film takes as long as reading and writing it, so who asks is answered that it
//!   is being made, and asks again. The job runs on a thread of the framework, one for a copy however many ask, a few at a time
//!   for a user and in all; the next is answered busy and starts nothing.
//! - **The store** (`media/plain-copies`) is a folder of this server's disk, `<two hex digits>/<key>.<extension>`, named as a
//!   variant is ([`super::variant`]): by the file's place and version, so an edited file gets a new copy. A copy is as large as
//!   its film, so the limit (`@max-mb`) is held over the whole folder, by who adds one, before it is written: what was
//!   not played for longest goes. With 0 no copy is made.
//! - **A failure** is answered again for a while and not tried at each ask: six hours for a file that no copy can be made of,
//!   ten minutes for any other reason but a helper that was busy.

use std::collections::HashMap;
use std::fs::{File, FileTimes, Metadata};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use moqui_core::context::{conf_env, framework_thread, ExecutionContextFactory};

use super::pool::JobError;
use super::resources::{self, ResourceStore};
use super::settings::MediaSettings;
use super::types::{MediaSource, StoredMedia, VariantState};
use super::variant::{put_whole, variant_base, variant_key};
use super::{expire, jobs, lock, probe_cache};

/// What a copy is, in its name's key. Another number when a copy is to leave out more than those made before it.
const WHAT: &str = "plain 1";
/// The extensions a copy may have, as [`jobs::extension_of_container`] names them.
const EXTENSIONS: [&str; 7] = ["mp4", "m4a", "webm", "mkv", "ogg", "wav", "mp3"];
/// The copies being made or waiting for a helper at a time, and those of one user.
const MOST: usize = 16;
const MOST_OF_USER: usize = 4;
/// How long a failure that is not the file's own is answered again.
const FAILED_FOR: Duration = Duration::from_secs(10 * 60);
/// A copy played this lately goes last when room is made.
const JUST_NOW: Duration = Duration::from_secs(10 * 60);
const DAY: Duration = Duration::from_secs(24 * 3600);

/// The copies being made in this process, by their place in the store, with who asked first; and what failed lately.
#[derive(Default)]
pub(super) struct Making {
    now: Mutex<HashMap<PathBuf, String>>,
    failed: Mutex<HashMap<PathBuf, (Instant, JobError)>>,
}

impl Making {
    /// Takes the making of the copy at `base` for `who`: `Ok(true)` when it is the caller's to make, `Ok(false)` when it is
    /// being made.
    fn take(&self, base: &Path, who: &str) -> Result<bool, JobError> {
        let mut now = lock(&self.now);
        if now.contains_key(base) {
            return Ok(false);
        }
        if now.len() >= MOST || now.values().filter(|user| *user == who).count() >= MOST_OF_USER {
            return Err(JobError::Busy);
        }
        now.insert(base.to_path_buf(), who.to_string());
        Ok(true)
    }

    fn done(&self, base: &Path, outcome: Result<(), JobError>) {
        if let Err(error) = outcome {
            if !matches!(error, JobError::Busy | JobError::NotFound) {
                let mut failed = lock(&self.failed);
                failed.retain(|_, (at, _)| at.elapsed() < FAILED_FOR);
                failed.insert(base.to_path_buf(), (Instant::now(), error));
            }
        }
        lock(&self.now).remove(base);
    }

    fn failed_lately(&self, base: &Path) -> Option<JobError> {
        let failed = lock(&self.failed);
        failed
            .get(base)
            .filter(|(at, _)| at.elapsed() < FAILED_FOR)
            .map(|(_, error)| error.clone())
    }
}

/// The making of one copy, given back when it ends, whatever way.
struct Turn {
    base: PathBuf,
    outcome: Option<Result<(), JobError>>,
}

impl Turn {
    fn end(mut self, outcome: Result<(), JobError>) {
        self.outcome = Some(outcome);
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let outcome = self
            .outcome
            .take()
            .unwrap_or_else(|| Err(JobError::Failed("the copy's job stopped".to_string())));
        super::media().plain.done(&self.base, outcome);
    }
}

/// The store as the conf has it now.
pub(super) struct Store {
    folder: PathBuf,
    location: String,
    max_bytes: u64,
}

impl Store {
    fn open(factory: &ExecutionContextFactory) -> Result<Self, JobError> {
        let location = match conf_env::setting("media/plain-copies@location").trim() {
            "" => "runtime://tmp/media-plain".to_string(),
            location => location.trim_end_matches('/').to_string(),
        };
        let folder = factory
            .resource()
            .get(&location)
            .ok()
            .and_then(|reference| reference.file_path().map(Path::to_path_buf))
            .filter(|path| !moqui_lib::vfs::is_from_overlay(path))
            .ok_or_else(|| {
                JobError::NotAvailable("media/plain-copies@location is no folder of this server's disk".to_string())
            })?;
        let mb = conf_env::setting("media/plain-copies@max-mb")
            .trim()
            .parse()
            .unwrap_or(20_480);
        Ok(Self::at(folder, location, mb))
    }

    pub(super) fn at(folder: PathBuf, location: String, max_mb: u64) -> Self {
        Self {
            folder,
            location,
            max_bytes: max_mb.saturating_mul(1024 * 1024),
        }
    }

    /// The copy named `name` (`<two hex digits>/<key>`), when it is there. It counts as played.
    pub(super) fn kept(&self, name: &str) -> Option<StoredMedia> {
        EXTENSIONS.iter().find_map(|extension| {
            let file = format!("{name}.{extension}");
            let path = self.folder.join(&file);
            let meta = std::fs::symlink_metadata(&path).ok().filter(Metadata::is_file)?;
            if age(last_used(&meta)) > JUST_NOW / 2 {
                let now = FileTimes::new().set_accessed(SystemTime::now());
                if let Err(error) = File::open(&path).and_then(|file| file.set_times(now)) {
                    tracing::debug!("A copy's time of use was not set: {error}");
                }
            }
            Some(StoredMedia {
                location: format!("{}/{file}", self.location),
                content_type: jobs::content_type_of(extension).to_string(),
                ..StoredMedia::default()
            })
        })
    }

    /// Whether a copy of `bytes` can be in the store at all.
    pub(super) fn takes(&self, bytes: u64) -> Result<(), JobError> {
        if self.max_bytes == 0 {
            return Err(JobError::NotAvailable("media/plain-copies@max-mb is 0".to_string()));
        }
        if bytes > self.max_bytes {
            return Err(JobError::Refused(format!(
                "the file is over the {} MiB that all copies without metadata may take (media/plain-copies@max-mb)",
                self.max_bytes / (1024 * 1024)
            )));
        }
        Ok(())
    }

    /// Puts `file` into the store as `name.extension`, once there is room for it.
    pub(super) fn put(
        &self,
        name: &str,
        extension: &str,
        file: &Path,
        free: impl Fn(&Path) -> Option<u64>,
    ) -> Result<(), JobError> {
        let not_kept = |error: std::io::Error| JobError::Failed(format!("the copy was not kept: {error}"));
        let bytes = file.metadata().map_err(not_kept)?.len();
        self.takes(bytes)?;
        let target = self.folder.join(format!("{name}.{extension}"));
        let folder = target.parent().unwrap_or(&self.folder);
        moqui_lib::private_fs::create_dir_all(folder).map_err(not_kept)?;
        self.settle(bytes);
        if free(folder).is_some_and(|free| free < bytes.saturating_add(jobs::DISK_FLOOR)) {
            return Err(JobError::NoSpace);
        }
        put_whole(
            &target.to_string_lossy(),
            // copied, and not moved: the helper that wrote it may still have it open
            |part| std::fs::copy(file, part).map(|_| ()).map_err(not_kept),
            |part, target| std::fs::rename(part, target).map_err(not_kept),
            |part| {
                let _ = std::fs::remove_file(part);
            },
            |target| Path::new(target).is_file(),
        )?;
        // others may have added theirs meanwhile
        self.settle(0);
        Ok(())
    }

    /// Removes the copies not played for longest until `more` bytes fit within the limit, and what a stopped server left
    /// half written. The files removed.
    pub(super) fn settle(&self, more: u64) -> usize {
        let mut removed = 0;
        let mut total = more;
        let mut kept = Vec::new();
        let files = |folder: &Path| {
            std::fs::read_dir(folder)
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .map(|entry| (entry.file_name().to_string_lossy().into_owned(), entry.path()))
        };
        for (shard, folder) in files(&self.folder) {
            // no link is followed, and no other file is counted or removed
            if shard.len() != 2 || !std::fs::symlink_metadata(&folder).is_ok_and(|meta| meta.is_dir()) {
                continue;
            }
            for (name, path) in files(&folder) {
                let Some(meta) = std::fs::symlink_metadata(&path).ok().filter(Metadata::is_file) else {
                    continue;
                };
                if name.contains(expire::PART) {
                    if age(last_used(&meta)) >= DAY {
                        removed += usize::from(super::remove_kept_file(&path));
                    } else {
                        total = total.saturating_add(meta.len());
                    }
                } else if expire::variant_name(&name) {
                    total = total.saturating_add(meta.len());
                    kept.push((last_used(&meta), meta.len(), path));
                }
            }
        }
        kept.sort_unstable();
        for (_, bytes, path) in kept {
            if total <= self.max_bytes {
                break;
            }
            if super::remove_kept_file(&path) {
                removed += 1;
                total = total.saturating_sub(bytes);
            }
        }
        removed
    }
}

fn last_used(meta: &Metadata) -> SystemTime {
    let at = |time: std::io::Result<SystemTime>| time.unwrap_or(SystemTime::UNIX_EPOCH);
    at(meta.accessed()).max(at(meta.modified()))
}

fn age(at: SystemTime) -> Duration {
    SystemTime::now().duration_since(at).unwrap_or_default()
}

/// The most a copy may take of a source of `bytes`: the source, and room for another container's index.
pub(super) fn most(bytes: u64) -> u64 {
    bytes.saturating_add(bytes / 8).saturating_add(64 * 1024 * 1024)
}

/// The copy of `source` without its metadata: where it is kept; or that it is being made, which `start` begins; or why there
/// is none. It never waits for the copy.
///
/// # Errors
///
/// The source not found, or too many copies being made (`busy`).
pub fn plain_copy(
    factory: &Arc<ExecutionContextFactory>,
    source: &MediaSource,
    start: bool,
) -> Result<VariantState, JobError> {
    let settings = MediaSettings::current();
    let version = resources::source_version(factory, source)?;
    let store = match Store::open(factory) {
        Ok(store) => store,
        Err(error) => return Ok(VariantState::Absent(Some(error))),
    };
    let key = super::name_key();
    let name = variant_base("", &variant_key(&key, &version, WHAT));
    let name = name.trim_start_matches('/').to_string();
    if let Some(kept) = store.kept(&name) {
        return Ok(VariantState::Kept(kept));
    }
    let base = store.folder.join(&name);
    let making = &super::media().plain;
    if lock(&making.now).contains_key(&base) {
        return Ok(VariantState::Making);
    }
    let mark = probe_cache::mark_location(&settings.variant_location, &key, &version, WHAT);
    let failed = making
        .failed_lately(&base)
        .or_else(|| probe_cache::failed_lately(&ResourceStore { factory }, &mark, probe_cache::now_ms()));
    if let Some(failed) = failed {
        return Ok(VariantState::Failed(failed));
    }
    let size = version.size.unwrap_or(0);
    let pool = store.takes(size).and_then(|()| super::ready_pool(factory, &settings)).and_then(|pool| {
        if pool.hello().is_some_and(|hello| !hello.strips()) {
            return Err(JobError::NotAvailable(
                "the media helper is older than this server and makes no copy without metadata; build or install it again"
                    .to_string(),
            ));
        }
        Ok(pool)
    });
    let pool = match pool {
        Ok(pool) if start => pool,
        other => return Ok(VariantState::Absent(other.err())),
    };
    let who = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    if !making.take(&base, &who)? {
        return Ok(VariantState::Making);
    }
    let turn = Turn { base, outcome: None };
    let (factory, source) = (Arc::clone(factory), source.clone());
    let spawned = std::thread::Builder::new()
        .name("moqui-media-plain".to_string())
        .spawn(framework_thread(move || {
            let context = factory.new_context();
            let _entered = context.enter();
            // the caller's access to the file is checked before
            let _authz = context.disable_authz();
            let jobs_base = super::job_base(&factory);
            let marked = probe_cache::marked(
                &ResourceStore { factory: &factory },
                &mark,
                &probe_cache::scratch(&jobs_base, "plain-failed"),
                probe_cache::now_ms(),
                || {
                    let input = resources::source_of_version(&factory, &source, &version)?;
                    let jobs = jobs::Jobs {
                        // nobody waits for it
                        queue_wait: settings.job_timeout,
                        who: Some(who),
                        ..super::jobs_of(&pool, &jobs_base, &settings, &source)
                    };
                    jobs.strip(input, |file, extension| {
                        store.put(&name, extension, file, jobs::free_bytes)
                    })
                },
            );
            if let Err(error) = &marked {
                tracing::warn!("No copy without metadata was made of a media file: {}", error.message());
            }
            turn.end(marked);
        }));
    match spawned {
        Ok(_) => Ok(VariantState::Making),
        Err(error) => Err(JobError::Failed(format!("no thread for the copy: {error}"))),
    }
}

/// Brings the store within its limit, and takes away what a stopped server left (the daily `expire#MediaVariants`).
pub(super) fn sweep(factory: &ExecutionContextFactory) -> usize {
    Store::open(factory).map_or(0, |store| store.settle(0))
}

#[cfg(test)]
#[path = "plain_tests.rs"]
mod tests;
