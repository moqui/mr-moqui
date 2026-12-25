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

//! A media job's directories (plans/archive/Media.md §2.2 "Files in and out", docs/interfaces/Media-Helper.md "Jobs"): under
//! the helpers' root, `runtime://tmp/media/<job>`, `in` (the job's copy of its source) and `work` (the helper's
//! outputs). The helper is started with that root alone (`--root`) and on Linux holds itself to it with Landlock, so
//! every source is copied in, a local file too: the copy costs a big file's bytes once more on disk, and its time, which
//! the job's own decoding dwarfs, and it keeps every other directory of the server out of the helper's reach. The paths
//! the helper is given are absolute and resolved (no link), so its own checks and its sandbox see the same paths. An
//! output the helper names is taken only when it is the path asked for, inside the work directory, a plain file and no
//! link. The job's directory is removed when the job is done, failed or not (a removal that fails is logged and the job
//! goes on).

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use moqui_media::proto::JobDirs;

use super::pool::JobError;

/// A sequence for the job directories' names in this process.
static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

/// A job's directories, removed when dropped.
pub(crate) struct JobDir {
    root: PathBuf,
    inputs: PathBuf,
    work: PathBuf,
    /// The most bytes of an input, which the helper is told too.
    max_input: u64,
    /// The most bytes of what the job writes ([`JobDir::writing_at_most`]).
    max_output: u64,
}

/// Where a running job writes, and the most it may: what the pool looks at while the job runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OutputWatch {
    pub work: PathBuf,
    pub most: u64,
}

impl OutputWatch {
    /// Why the job is to end: its files are over the most.
    pub(crate) fn over(&self) -> Option<JobError> {
        let written: u64 = std::fs::read_dir(&self.work)
            .ok()?
            .filter_map(|entry| entry.ok()?.metadata().ok())
            .map(|meta| meta.len())
            .sum();
        (written > self.most).then(|| output_too_large(self.most))
    }
}

/// What a caller of the pool made for its job.
pub(crate) trait JobFiles {
    fn output_watch(&self) -> Option<OutputWatch> {
        None
    }
}

impl JobFiles for () {}

impl JobFiles for JobDir {
    fn output_watch(&self) -> Option<OutputWatch> {
        Some(OutputWatch {
            work: self.work.clone(),
            most: self.max_output,
        })
    }
}

impl JobDir {
    /// Makes a job's directory under `base` (made when missing): `<base>/<job>/in` and `<base>/<job>/work`, its input at
    /// most `max_input` bytes.
    pub(crate) fn new(base: &Path, max_input: u64) -> Result<JobDir, JobError> {
        let failed = |error: io::Error| JobError::Failed(format!("the media job's directory was not made: {error}"));
        std::fs::create_dir_all(base).map_err(failed)?;
        let base = base.canonicalize().map_err(failed)?;
        loop {
            let name = format!("job-{}-{}", std::process::id(), NEXT_DIR.fetch_add(1, Ordering::SeqCst));
            let root = base.join(name);
            match std::fs::create_dir(&root) {
                Ok(()) => {}
                // one a process of the same id left
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(failed(error)),
            }
            let dir = JobDir {
                inputs: root.join("in"),
                work: root.join("work"),
                root,
                max_input,
                max_output: u64::MAX,
            };
            std::fs::create_dir(&dir.inputs).map_err(failed)?;
            std::fs::create_dir(&dir.work).map_err(failed)?;
            return Ok(dir);
        }
    }

    /// The directory of a job that writes at most `most` bytes.
    pub(crate) fn writing_at_most(mut self, most: u64) -> JobDir {
        self.max_output = most;
        self
    }

    /// The job's directories as the helper is told them, with the most bytes of an input and of the output.
    pub(crate) fn dirs(&self) -> JobDirs {
        JobDirs {
            inputs: vec![text(&self.inputs)],
            work: text(&self.work),
            max_input_bytes: Some(self.max_input),
            max_output_bytes: (self.max_output < u64::MAX).then_some(self.max_output),
        }
    }

    /// A local file copied into the job's input directory, since the helper reads nothing outside its root: its path.
    pub(crate) fn copy_in(&self, file: &Path) -> Result<String, JobError> {
        self.copy_in_as(file, "input")
    }

    /// A local file copied into the job's input directory as `name.<its extension>`: its path.
    pub(crate) fn copy_in_as(&self, file: &Path, name: &str) -> Result<String, JobError> {
        let failed = |error: io::Error| JobError::Failed(format!("the source file could not be read: {error}"));
        let meta = std::fs::metadata(file).map_err(failed)?;
        if !meta.is_file() {
            return Err(JobError::NotFound);
        }
        if meta.len() > self.max_input {
            return Err(too_large(self.max_input));
        }
        let extension = file
            .extension()
            .map(|extension| extension.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut source = std::fs::File::open(file).map_err(failed)?;
        self.spool_as(&mut source, name, &extension)
    }

    /// `source` copied into the job's input directory as `input.<extension>`, at most the job's most bytes: its path.
    pub(crate) fn spool(&self, source: &mut dyn Read, extension: &str) -> Result<String, JobError> {
        self.spool_as(source, "input", extension)
    }

    /// `source` copied into the job's input directory as `name.<extension>`, at most the job's most bytes: its path.
    pub(crate) fn spool_as(&self, source: &mut dyn Read, name: &str, extension: &str) -> Result<String, JobError> {
        let path = self.inputs.join(file_name(name, extension));
        let failed = |error: io::Error| JobError::Failed(format!("the source was not spooled: {error}"));
        let mut file = std::fs::File::create(&path).map_err(failed)?;
        let copied = io::copy(&mut source.take(self.max_input.saturating_add(1)), &mut file).map_err(failed)?;
        if copied > self.max_input {
            return Err(too_large(self.max_input));
        }
        file.flush().map_err(failed)?;
        Ok(text(&path))
    }

    /// Where the helper writes the output `name.<extension>`.
    pub(crate) fn output(&self, name: &str, extension: &str) -> String {
        text(&self.work.join(file_name(name, extension)))
    }

    /// The output the helper says it wrote, `answered`, when it is `asked`: inside the work directory, a plain file and
    /// no link, within the job's most. Its path.
    pub(crate) fn take_output(&self, answered: &str, asked: &str) -> Result<PathBuf, JobError> {
        let refused = |why: &str| JobError::Refused(format!("the media helper's output was refused: {why}"));
        if answered != asked || !self.dirs().holds_output(answered) {
            return Err(refused("it is not the file asked for, in the job's work directory"));
        }
        let path = PathBuf::from(answered);
        let meta = std::fs::symlink_metadata(&path).map_err(|_| refused("it is not there"))?;
        if !meta.file_type().is_file() {
            return Err(refused("it is not a plain file"));
        }
        if meta.len() > self.max_output {
            return Err(output_too_large(self.max_output));
        }
        match path.canonicalize() {
            Ok(resolved) if resolved.parent() == Some(self.work.as_path()) => Ok(resolved),
            _ => Err(refused("it is outside the job's work directory")),
        }
    }

    /// The job's root, for the tests.
    #[cfg(test)]
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }
}

impl Drop for JobDir {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.root) {
            if error.kind() != io::ErrorKind::NotFound {
                tracing::error!(
                    "The media job directory {} was not removed: {error}",
                    self.root.display()
                );
            }
        }
    }
}

/// Refused: a source over `max-input-mb`.
pub(crate) fn too_large(max_bytes: u64) -> JobError {
    JobError::Refused(format!(
        "the source is over the most media processing reads ({} MiB, media@max-input-mb)",
        max_bytes / (1024 * 1024)
    ))
}

/// What a job would make is over the most: as a preset that cannot be made of the file, so it is not tried again soon.
fn output_too_large(most: u64) -> JobError {
    JobError::Helper {
        code: "unsupported".to_string(),
        message: format!(
            "what is made of the file is over {} MiB, the most for a file of its size",
            most / (1024 * 1024)
        ),
    }
}

/// `name.extension`, the extension cut to letters and digits (at most 8); `name` alone when none is left.
fn file_name(name: &str, extension: &str) -> String {
    let extension: String = extension
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(8)
        .collect::<String>()
        .to_ascii_lowercase();
    if extension.is_empty() {
        name.to_string()
    } else {
        format!("{name}.{extension}")
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
