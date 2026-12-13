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

//! A media job's files through the resource facade (plans/archive/Media.md §2.2 "Files in and out"): a source on the local
//! disk (`file://`, `runtime://`, a component's file) is copied from its file; any other (`dbresource://`, `git://`, a
//! version of a file) is read through the facade a window at a time; either way into the job's directory, at most
//! `media@max-input-mb` (the helper reads nothing outside its root). Outputs are stored through the facade, streamed
//! from the job's directory.

use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::resource::source::ByteSource;

use super::jobdir::too_large;
use super::jobs::SourceInput;
use super::pool::JobError;
use super::variant::{put_whole, SourceVersion, VariantStore};
use super::MediaSource;

/// The bytes read from a source at a time.
const WINDOW: usize = 1024 * 1024;

fn not_found() -> JobError {
    JobError::NotFound
}

fn failed(error: impl std::fmt::Display) -> JobError {
    JobError::Failed(format!("the media source could not be read: {error}"))
}

/// The location `source` is opened at: with `#<version>` when it names a version.
fn opened_at(source: &MediaSource) -> String {
    match source.version_name.as_deref().filter(|version| !version.is_empty()) {
        Some(version) => format!("{}#{version}", source.location),
        None => source.location.clone(),
    }
}

/// What `source` is, for its variants' names: its version name, size and time.
pub(crate) fn source_version(
    factory: &ExecutionContextFactory,
    source: &MediaSource,
) -> Result<SourceVersion, JobError> {
    let resource = factory.resource();
    if let Some(version) = source.version_name.as_deref().filter(|version| !version.is_empty()) {
        let opened = resource
            .open(&opened_at(source))
            .map_err(failed)?
            .ok_or_else(not_found)?;
        return Ok(SourceVersion {
            location: source.location.clone(),
            version: Some(version.to_string()),
            size: Some(opened.stat.size),
            modified: opened.stat.last_modified,
        });
    }
    let change = resource
        .last_change(&source.location)
        .map_err(failed)?
        .filter(|change| change.is_file)
        .ok_or_else(not_found)?;
    Ok(version_of_change(&source.location, &change))
}

/// What the file at `location` is by its last change, for its variants' names: as `source_version` reads it, and as a
/// listing's rows carry it (`get#CachedProbes`, `probe_cache::version_of_row`).
pub(crate) fn version_of_change(location: &str, change: &moqui_core::context::ResourceChangeInfo) -> SourceVersion {
    SourceVersion {
        location: location.to_string(),
        version: change.version_name.clone(),
        size: change.size,
        modified: change.date,
    }
}

/// The extension of a location's file name.
fn extension_of(location: &str) -> String {
    let name = location.rsplit('/').next().unwrap_or("");
    name.rsplit_once('.')
        .map(|(_, extension)| extension.to_string())
        .unwrap_or_default()
}

/// `source` as a job reads it: a local file (copied in), else a reader of its bytes (refused over `max_bytes`).
pub(crate) fn source_input(
    factory: &ExecutionContextFactory,
    source: &MediaSource,
    max_bytes: u64,
) -> Result<SourceInput, JobError> {
    let resource = factory.resource();
    if source.version_name.as_deref().is_none_or(str::is_empty) {
        let reference = resource.get(&source.location).map_err(failed)?;
        if let Some(path) = reference
            .file_path()
            .filter(|path| !moqui_lib::vfs::is_from_overlay(path))
        {
            if !path.is_file() {
                return Err(not_found());
            }
            return Ok(SourceInput::File(path.to_path_buf()));
        }
    }
    let opened = resource
        .open(&opened_at(source))
        .map_err(failed)?
        .ok_or_else(not_found)?;
    if opened.stat.size > max_bytes {
        return Err(too_large(max_bytes));
    }
    Ok(SourceInput::Stream {
        reader: Box::new(SourceReader {
            source: opened.source,
            offset: 0,
        }),
        size: Some(opened.stat.size),
        extension: extension_of(&source.location),
    })
}

/// A byte source read in order, a window at a time.
struct SourceReader {
    source: Arc<dyn ByteSource>,
    offset: u64,
}

impl Read for SourceReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let window = self
            .source
            .read_at(self.offset, buf.len().min(WINDOW))
            .map_err(|error| io::Error::other(error.to_string()))?;
        let count = window.len().min(buf.len());
        buf[..count].copy_from_slice(&window[..count]);
        self.offset += count as u64;
        Ok(count)
    }
}

/// Outputs stored through the resource facade.
pub(crate) struct ResourceStore<'a> {
    pub factory: &'a ExecutionContextFactory,
}

impl ResourceStore<'_> {
    /// Stores the file `file` at `location`, streamed.
    pub(crate) fn put_file(&self, location: &str, file: &Path) -> Result<(), JobError> {
        let stored =
            |error: &dyn std::fmt::Display| JobError::Failed(format!("the media output was not stored: {error}"));
        let mut input = std::fs::File::open(file).map_err(|error| stored(&error))?;
        let size = input.metadata().ok().map(|meta| meta.len());
        self.factory
            .resource()
            .write_from(location, &mut input, size)
            .map_err(|error| stored(&error))
    }
}

impl VariantStore for ResourceStore<'_> {
    fn read(&self, location: &str) -> Result<Option<Vec<u8>>, JobError> {
        self.factory
            .resource()
            .location_bytes(location)
            .map_err(|error| JobError::Failed(format!("the media variant could not be read: {error}")))
    }

    fn exists(&self, location: &str) -> Result<bool, JobError> {
        self.factory
            .resource()
            .stat(location)
            .map(|stat| stat.is_some_and(|stat| stat.is_file))
            .map_err(|error| JobError::Failed(format!("the media variant could not be read: {error}")))
    }

    /// Written under `<location>.part-<pid>-<n>` and renamed into place, so a variant is there whole or not at all; a
    /// temporary name a failure leaves is removed, and one a crash leaves is the expiry's.
    fn put(&self, location: &str, file: &Path) -> Result<(), JobError> {
        let resource = self.factory.resource();
        put_whole(
            location,
            |part| self.put_file(part, file),
            |part, location| {
                resource
                    .rename(part, location)
                    .map_err(|error| JobError::Failed(format!("the media variant was not put in place: {error}")))
            },
            |part| {
                if let Err(error) = resource.delete(part) {
                    tracing::warn!("A media variant's temporary file was not removed: {error}");
                }
            },
            |location| self.exists(location).unwrap_or(false),
        )
    }
}
