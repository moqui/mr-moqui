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

//! A job's source (docs/interfaces/Media-Helper.md "Sources in windows"): read as one version of its content, and given
//! to a helper that reads windows a part at a time, where the helper asks, rather than copied.
//!
//! - **One version** ([`JobSource`]): each part read is checked to be of the content the job began with, by the source's
//!   size and tag, and for a local file ([`LocalFile`]) by the file being the one opened, with the size and time it had.
//!   A source that changed, ended early or could not be read fails the job, whatever its helper made of it.
//! - **Windows** ([`Windows`]): the helper asks for an offset and a size; the thread that waits for the job reads them
//!   (it has the execution context a source in the database needs), writes them to the start of the job's window file and
//!   tells the helper. The file is opened before the job is sent and written through that handle alone, so nothing the
//!   helper puts in its place is ever written through. No byte of a source goes on a line.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

use moqui_core::resource::source::ByteSource;
use moqui_lib::error::Error;
use moqui_media::proto::{ReadWindow, Window};

use super::pool::JobError;

fn unread(error: &dyn std::fmt::Display) -> JobError {
    JobError::Failed(format!("the media source could not be read: {error}"))
}

fn changed() -> JobError {
    JobError::Failed("the media source changed while the job read it".to_string())
}

/// A local file as it was opened: what is put in its place later is not read, and no part of it is read once it was
/// written to (its size or time is another).
pub(crate) struct LocalFile {
    file: File,
    len: u64,
    modified: Option<SystemTime>,
}

impl LocalFile {
    pub(crate) fn open(path: &Path) -> Result<LocalFile, JobError> {
        let not_read = |error: std::io::Error| match error.kind() {
            std::io::ErrorKind::NotFound => JobError::NotFound,
            _ => unread(&error),
        };
        moqui_lib::proposal::check(path).map_err(not_read)?;
        // looked at before it is opened: opening a named pipe would wait for its writer
        if !std::fs::metadata(path).map_err(not_read)?.is_file() {
            return Err(JobError::NotFound);
        }
        let file = File::open(path).map_err(not_read)?;
        let meta = file.metadata().map_err(not_read)?;
        Ok(LocalFile {
            file,
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

impl ByteSource for LocalFile {
    fn len(&self) -> u64 {
        self.len
    }

    /// One job reads it, a part at a time, so its place in the file is nobody else's.
    fn read_at(&self, offset: u64, max: usize) -> Result<Vec<u8>, Error> {
        let io = |error: std::io::Error| Error::new(error.to_string());
        let mut file = &self.file;
        file.seek(SeekFrom::Start(offset)).map_err(io)?;
        let mut bytes = Vec::with_capacity(max);
        file.take(max as u64).read_to_end(&mut bytes).map_err(io)?;
        // looked at after the read, so what was read is from before any change not seen here
        let now = self.file.metadata().map_err(io)?;
        if now.len() != self.len || now.modified().ok() != self.modified {
            return Err(Error::new("the file was written to while the job read it"));
        }
        Ok(bytes)
    }
}

/// A job's source, each part of it read as of the version it was when the job was asked for.
pub(crate) struct JobSource {
    source: Arc<dyn ByteSource>,
    len: u64,
    tag: Option<String>,
}

impl JobSource {
    pub(crate) fn new(source: Arc<dyn ByteSource>) -> JobSource {
        JobSource {
            len: source.len(),
            tag: source.tag(),
            source,
        }
    }

    pub(crate) fn len(&self) -> u64 {
        self.len
    }

    /// `most` bytes from `offset`, fewer only at the end.
    pub(crate) fn read(&self, offset: u64, most: usize) -> Result<Vec<u8>, JobError> {
        let left = self.len.saturating_sub(offset);
        let want = usize::try_from(left).unwrap_or(usize::MAX).min(most);
        if want == 0 {
            return Ok(Vec::new());
        }
        let bytes = self.source.read_at(offset, want).map_err(|error| unread(&error))?;
        if bytes.len() != want || self.source.len() != self.len || self.source.tag() != self.tag {
            return Err(changed());
        }
        Ok(bytes)
    }
}

/// A job's source as its helper reads it: the window file, and why the source is no longer read, once it is not.
pub(crate) struct Windows {
    source: JobSource,
    file: File,
    failed: Option<JobError>,
}

impl Windows {
    /// The windows of `source`, put in `file`, which is made (nothing of the name may be there).
    pub(crate) fn new(source: JobSource, file: &Path) -> Result<Windows, JobError> {
        let file = File::create_new(file)
            .map_err(|error| JobError::Failed(format!("the media job's window file was not made: {error}")))?;
        Ok(Windows {
            source,
            file,
            failed: None,
        })
    }

    /// The window `read` asks for, put in the window file; one that cannot be had fails the job ([`Windows::failed`]).
    pub(crate) fn answer(&mut self, read: &ReadWindow) -> Window {
        let bytes = match &self.failed {
            Some(_) => None,
            None => match self.put(read) {
                Ok(bytes) => Some(bytes),
                Err(why) => {
                    self.failed = Some(why);
                    None
                }
            },
        };
        Window { read: read.read, bytes }
    }

    fn put(&mut self, read: &ReadWindow) -> Result<u32, JobError> {
        let bytes = self.source.read(read.offset, read.bytes as usize)?;
        self.file
            .seek(SeekFrom::Start(0))
            .and_then(|_| self.file.write_all(&bytes))
            .map_err(|error| JobError::Failed(format!("the media job's window was not written: {error}")))?;
        u32::try_from(bytes.len()).map_err(|_| changed())
    }

    /// Why the job is to fail whatever the helper answers: a window it was not given.
    pub(crate) fn failed(&mut self) -> Option<JobError> {
        self.failed.take()
    }
}

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;
