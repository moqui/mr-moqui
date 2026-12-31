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

//! Silero's voice activity detector on TinyASR's runtime: how likely a voice is in each 32 ms of a sound.

use std::path::Path;
use std::rc::Rc;

use tinyasr::{Vad, VadState};

use super::recognizer::read;
use crate::{Error, Result};

/// The samples it hears at a time, at 16 kHz.
const WINDOW: usize = 512;

/// One sound as it comes.
pub struct Detector {
    vad: Rc<Vad>,
    state: VadState,
    waiting: Vec<f32>,
}

/// Loads the detector's ONNX file, unzipped when its name ends in `.gz`.
///
/// # Errors
///
/// The file cannot be read, or is not Silero's.
pub fn load(path: &Path) -> Result<Rc<Vad>> {
    let vad = Vad::from_onnx(&read(path)?).map_err(|why| Error::format(path, why))?;
    Ok(Rc::new(vad))
}

impl Detector {
    pub fn new(vad: Rc<Vad>) -> Self {
        Detector {
            vad,
            state: VadState::new(),
            waiting: Vec::new(),
        }
    }

    /// More of the sound: how likely a voice is in the windows that end in it, the most of them; `None` when none does.
    pub fn push(&mut self, pcm: &[f32]) -> Option<f32> {
        self.waiting.extend_from_slice(pcm);
        let mut most = None;
        let (windows, rest) = self.waiting.as_chunks::<WINDOW>();
        for window in windows {
            let voice = self.vad.chunk(&mut self.state, window);
            most = Some(most.map_or(voice, |most: f32| most.max(voice)));
        }
        self.waiting = rest.to_vec();
        most
    }
}
