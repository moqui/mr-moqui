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

//! TinyASR, speech to text for a weak CPU: a recognizer of a few languages with Silero's voice activity detector, and
//! TinyLID, which tells the language spoken. Its files are gzipped as their publisher made them, and read so.

use std::io::Read;
use std::path::Path;
use std::rc::Rc;

use rayon::prelude::*;
use tinyasr::{lid, Event, Files, Models, Options, Session, Transcription, Word};

use crate::{Error, Result};

/// The most a file may be once unzipped: the largest is about 40 MB, and a crafted one must not fill the memory.
const MAX_FILE: u64 = 256 << 20;

/// The recognizer of one pack of languages, and the detector of the language when it was loaded with one.
pub struct Recognizer {
    models: Models,
    detector: Option<lid::Model>,
}

/// How to recognize.
#[derive(Debug, Clone)]
pub struct Hearing {
    /// One of [`Recognizer::languages`], or a plain language of one of them.
    pub language: String,
    /// The beam's width; 1 is greedy, the fastest.
    pub beam: usize,
    /// Names and words to expect, which the recognizer then prefers.
    pub phrases: Vec<String>,
}

impl Recognizer {
    /// Loads the recognizer at `asr`, the voice activity detector at `vad` and, when given, the language detector at
    /// `languages`; each is unzipped when its name ends in `.gz`.
    ///
    /// # Errors
    ///
    /// A file cannot be read, or is not what it should be.
    pub fn load(asr: &Path, vad: &Path, languages: Option<&Path>) -> Result<Self> {
        let vad_bytes = read(vad)?;
        let mut models = Models::load(Files {
            asr: &read(asr)?,
            vad: &vad_bytes,
        })
        .map_err(|why| Error::format(asr, why))?;
        let threads = rayon::current_num_threads();
        models.set_parallel_for(threads, in_pool);
        let detector = languages
            .map(|path| {
                let mut detector = lid::Model::from_bytes(&read(path)?).map_err(|why| Error::format(path, why))?;
                detector.set_vad(&vad_bytes).map_err(|why| Error::format(vad, why))?;
                detector.set_parallel_for(threads, in_pool);
                Ok::<_, Error>(detector)
            })
            .transpose()?;
        Ok(Recognizer { models, detector })
    }

    /// The codes of the languages it recognizes.
    pub fn languages(&self) -> Vec<&str> {
        self.models.langs()
    }

    /// Which of its languages is spoken in `pcm` (16 kHz), with how sure it is; `None` when there is no speech, or no
    /// detector was loaded.
    pub fn detect(&self, pcm: &[f32]) -> Option<(String, f32)> {
        self.detector.as_ref()?.detect(pcm, &self.languages())
    }

    /// The words of a whole recording (16 kHz), a piece of up to about 20 s at a time; `on_piece` gets each piece as it
    /// is ready and ends the work with `false`.
    ///
    /// # Errors
    ///
    /// The language is not one of its own.
    pub fn transcribe(&self, pcm: &[f32], how: &Hearing, mut on_piece: impl FnMut(Vec<Word>) -> bool) -> Result<()> {
        let mut work = Transcription::new(&self.models, &how.language, how.beam).map_err(refused)?;
        if !how.phrases.is_empty() {
            work.set_context_phrases(&phrases(how), 0.0);
        }
        work.push(pcm);
        work.finish();
        for piece in work {
            if !on_piece(piece) {
                break;
            }
        }
        Ok(())
    }
}

/// The parallel loop TinyASR splits its larger steps with: the engine's compute pool.
fn in_pool(count: usize, task: &(dyn Fn(usize) + Sync)) {
    (0..count).into_par_iter().for_each(task);
}

fn phrases(how: &Hearing) -> Vec<&str> {
    how.phrases.iter().map(String::as_str).collect()
}

fn refused(why: String) -> Error {
    Error::invalid("TinyAsr", why)
}

/// What a push changed.
#[derive(Debug, Default)]
pub struct Heard {
    /// Words that are final now, a sentence or a part of one each.
    pub committed: Vec<Vec<Word>>,
    /// The words after those, which may still change; `None` when this push did not change them.
    pub open: Option<Vec<Word>>,
}

#[ouroboros::self_referencing]
struct Running {
    recognizer: Rc<Recognizer>,
    #[borrows(recognizer)]
    #[not_covariant]
    session: Session<'this>,
}

/// A live transcription in one language.
pub struct Live(Running);

impl Live {
    /// Starts one. `low_cpu` spends less on the words that may still change.
    ///
    /// # Errors
    ///
    /// The language is not one of the recognizer's.
    pub fn open(recognizer: Rc<Recognizer>, how: &Hearing, low_cpu: bool) -> Result<Self> {
        let running = Running::try_new(recognizer, |recognizer| {
            let options = Options {
                beam: how.beam,
                low_cpu,
                ..Options::default()
            };
            let mut session = Session::new(&recognizer.models, &how.language, options).map_err(refused)?;
            if !how.phrases.is_empty() {
                session.set_context_phrases(&phrases(how), 0.0);
            }
            Ok::<_, Error>(session)
        })?;
        Ok(Live(running))
    }

    /// Hears more audio (16 kHz, any length).
    pub fn push(&mut self, pcm: &[f32]) -> Heard {
        heard(self.0.with_session_mut(|session| session.push(pcm)))
    }

    /// Ends the audio: what was open is committed, and nothing more is heard.
    pub fn finish(&mut self) -> Heard {
        heard(self.0.with_session_mut(|session| session.finish()))
    }
}

fn heard(events: Vec<Event>) -> Heard {
    let mut out = Heard::default();
    for event in events {
        match event {
            Event::Commit(words) if !words.is_empty() => out.committed.push(words),
            Event::Partial { mut open, tail } => {
                open.extend(tail);
                out.open = Some(open);
            }
            // Replace comes of the paragraph model, which is not loaded
            Event::Commit(_) | Event::Replace(_) | Event::Eou { .. } => {}
        }
    }
    out
}

/// A file's bytes, unzipped when its name ends in `.gz`.
pub(super) fn read(path: &Path) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
    let zipped = path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("gz"));
    let mut bytes = Vec::new();
    let read = if zipped {
        flate2::read::GzDecoder::new(file)
            .take(MAX_FILE + 1)
            .read_to_end(&mut bytes)
    } else {
        file.take(MAX_FILE + 1).read_to_end(&mut bytes)
    };
    read.map_err(|e| Error::io(path, e))?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(Error::format(path, format!("over {} MiB", MAX_FILE >> 20)));
    }
    Ok(bytes)
}

#[cfg(test)]
#[path = "recognizer_tests.rs"]
mod tests;
