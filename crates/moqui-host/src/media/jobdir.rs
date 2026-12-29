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
//! the helpers' root, `runtime://tmp/media/<job>`, `in` (the job's source: its window file, or a copy of it) and `work`
//! (the helper's outputs). The helper is started with that root alone (`--root`) and on Linux holds itself to it with
//! Landlock, so no source is read where it is, a local file neither: the server gives the helper the parts it asks for
//! ([`super::window`]), or for a helper from before that, and for the many files of a recording, copies the source in.
//! Either keeps every other directory of the server out of the helper's reach. The paths
//! the helper is given are absolute and resolved (no link), so its own checks and its sandbox see the same paths. An
//! output the helper names is taken only when it is the path asked for, inside the work directory, a plain file and no
//! link. The job's directory is removed when the job is done, failed or not (a removal that fails is logged and the job
//! goes on).

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use moqui_media::proto::{JobDirs, Windowed};

use super::jobs::SourceInput;
use super::pool::JobError;
use super::window::{JobSource, Windows};

/// A sequence for the job directories' names in this process.
static NEXT_DIR: AtomicU64 = AtomicU64::new(1);
/// The bytes of a source copied at a time.
const COPY_WINDOW: usize = 1024 * 1024;

/// A job's directories, removed when dropped.
pub(crate) struct JobDir {
    root: PathBuf,
    inputs: PathBuf,
    work: PathBuf,
    /// The most bytes of an input, which the helper is told too.
    max_input: u64,
    /// The most bytes of what the job writes ([`JobDir::writing_at_most`]).
    max_output: u64,
    /// The source the helper reads in windows, and what it is told of it.
    windows: Option<(Windowed, Windows)>,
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

    /// The source its helper asks for in windows, when it does.
    fn windows(&mut self) -> Option<&mut Windows> {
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

    fn windows(&mut self) -> Option<&mut Windows> {
        self.windows.as_mut().map(|(_, windows)| windows)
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
                windows: None,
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
            windowed: self.windows.as_ref().map(|(windowed, _)| windowed.clone()),
        }
    }

    /// `input` as the helper reads it in windows, nothing of it copied: the path the job names it by.
    pub(crate) fn give_windows(&mut self, input: SourceInput) -> Result<String, JobError> {
        let path = text(&self.inputs.join(file_name("input", &input.extension)));
        // no name `file_name` makes: an input's has no dot first
        let file = self.inputs.join(".window");
        let source = JobSource::new(input.source);
        let windowed = Windowed {
            input: path.clone(),
            bytes: source.len(),
            file: text(&file),
        };
        self.windows = Some((windowed, Windows::new(source, &file)?));
        Ok(path)
    }

    /// `input` copied into the job's input directory as `name.<its extension>`, at most the job's most bytes: its path.
    pub(crate) fn copy_in(&self, input: SourceInput, name: &str) -> Result<String, JobError> {
        let source = JobSource::new(input.source);
        if source.len() > self.max_input {
            return Err(too_large(self.max_input));
        }
        let (path, mut file) = self.create(name, &input.extension)?;
        let mut at = 0;
        while at < source.len() {
            let window = source.read(at, COPY_WINDOW)?;
            file.write_all(&window).map_err(not_spooled)?;
            at += window.len() as u64;
        }
        Ok(path)
    }

    /// `bytes` of the server's own put in the job's input directory as `name.<extension>`: its path.
    pub(crate) fn put_in(&self, bytes: &[u8], name: &str, extension: &str) -> Result<String, JobError> {
        let (path, mut file) = self.create(name, extension)?;
        file.write_all(bytes).map_err(not_spooled)?;
        Ok(path)
    }

    fn create(&self, name: &str, extension: &str) -> Result<(String, std::fs::File), JobError> {
        let path = self.inputs.join(file_name(name, extension));
        let file = std::fs::File::create(&path).map_err(not_spooled)?;
        Ok((text(&path), file))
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

fn not_spooled(error: io::Error) -> JobError {
    JobError::Failed(format!("the source was not copied in: {error}"))
}

/// Refused: a source over `max-input-mb`, which is copied.
pub(crate) fn too_large(max_bytes: u64) -> JobError {
    JobError::Refused(format!(
        "the source is over the most media processing copies ({} MiB, media@max-input-mb)",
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
