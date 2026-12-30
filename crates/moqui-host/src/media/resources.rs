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
//! disk (`file://`, `runtime://`, a component's file) is read from its file, opened once; any other (`dbresource://`,
//! `git://`, a version of a file) through the facade's source, a window at a time. The job gives it to its helper
//! ([`super::window`]; the helper reads nothing outside its root). Outputs are stored through the facade, streamed from the
//! job's directory.

use std::path::Path;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::resource::source::quick_tag;

use super::jobs::SourceInput;
use super::pool::JobError;
use super::variant::{put_whole, SourceVersion, VariantStore};
use super::MediaSource;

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

/// What `source` is, for its variants' names: its content's name where the caller knows it and the source has that content
/// still, else its version name, size and time.
pub(crate) fn source_version(
    factory: &ExecutionContextFactory,
    source: &MediaSource,
) -> Result<SourceVersion, JobError> {
    let resource = factory.resource();
    if let Some(known) = &source.content {
        let address = resource.content_address(&opened_at(source)).map_err(failed)?;
        if let Some(address) = address.filter(|address| address.tag == known.tag) {
            return Ok(SourceVersion {
                location: String::new(),
                version: Some(known.name.clone()),
                size: Some(address.size),
                modified: None,
            });
        }
    }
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

/// `source` opened for a job whose answer is kept as `version`'s: refused when it is no longer that version, so nothing
/// made of a newer one is kept under an older one's name. What is opened stays the version it is ([`super::window`]).
pub(crate) fn source_of_version(
    factory: &ExecutionContextFactory,
    source: &MediaSource,
    version: &SourceVersion,
) -> Result<SourceInput, JobError> {
    let input = source_input(factory, source)?;
    let known = source.content.as_ref().filter(|_| version.is_by_content());
    let is_other = match known.and_then(|known| known.quick_tag.as_deref()) {
        Some(quick) => quick_tag(&*input.source).map_err(failed)? != quick,
        None => false,
    };
    if is_other || source_version(factory, source)? != *version {
        return Err(JobError::Failed(
            "the media source changed before the job read it".to_string(),
        ));
    }
    Ok(input)
}

/// `source` as a job reads it: a local file, else what the resource facade opens.
pub(crate) fn source_input(factory: &ExecutionContextFactory, source: &MediaSource) -> Result<SourceInput, JobError> {
    let resource = factory.resource();
    if source.version_name.as_deref().is_none_or(str::is_empty) {
        let reference = resource.get(&source.location).map_err(failed)?;
        if let Some(path) = reference
            .file_path()
            .filter(|path| !moqui_lib::vfs::is_from_overlay(path))
        {
            return SourceInput::file(path);
        }
    }
    let opened = resource
        .open(&opened_at(source))
        .map_err(failed)?
        .ok_or_else(not_found)?;
    Ok(SourceInput {
        source: opened.source,
        extension: extension_of(&source.location),
    })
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
