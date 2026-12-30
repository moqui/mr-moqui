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

//! Phonon, text to speech for a weak CPU, on ptts, its authors' runtime: a flow matching decoder that makes a latent for
//! each 80 ms, and the decoder of the Mimi codec. ptts spells out numbers and symbols, cuts the text into sentences and
//! ends each one, so the text goes to it as it was written.

use std::path::Path;

use ptts::preprocess::{Lang, Normalize};
use ptts::synth::{DeviceKind, Quant, SpeechOptions, Synth};

use crate::{Error, Result};

/// A loaded Phonon with its voices.
pub struct Phonon(Synth);

/// The files of a checkpoint.
#[derive(Debug, Clone, Copy)]
pub struct Parts<'a> {
    pub config: &'a Path,
    pub weights: &'a Path,
    pub tokenizer: &'a Path,
}

/// How to say a text; `None` is the model's own.
#[derive(Debug, Clone, Default)]
pub struct Saying {
    /// One of the voices added; `None` is the first by name.
    pub voice: Option<String>,
    pub temperature: Option<f32>,
    pub seed: Option<u64>,
    /// The tokens of text said in one go; a longer text is cut between sentences.
    pub max_tokens: Option<usize>,
}

impl Phonon {
    /// Loads a checkpoint that speaks `language` (`en`), at 32 bits or, with `quantized`, its linear weights at 8: less
    /// memory, and slower on a CPU with fast 32 bit products.
    ///
    /// # Errors
    ///
    /// The language is not one ptts can spell out, or a file is not what it should be.
    pub fn load(parts: Parts<'_>, language: &str, quantized: bool) -> Result<Self> {
        super::share_threads();
        let language: Lang = language.parse().map_err(failed)?;
        let config = config(parts.config)?;
        let synth = Synth::builder(config, parts.weights, Normalize::for_lang(language))
            .tokenizer_file(parts.tokenizer)
            .device(DeviceKind::Cpu)
            .quant(if quantized { Quant::Q80 } else { Quant::F32 })
            .build()
            .map_err(failed)?;
        Ok(Phonon(synth))
    }

    pub fn sample_rate(&self) -> u32 {
        self.0.sample_rate()
    }

    /// Adds the voice in `file` as `name`.
    ///
    /// # Errors
    ///
    /// The file holds no voice of this model.
    pub fn add_voice(&mut self, name: &str, file: &Path) -> Result<()> {
        self.0.add_voice_file(name, file).map_err(failed)
    }

    /// Says `text`, giving `on_audio` the samples as they are made; `false` from it ends the speech. Answers whether it
    /// was ended so.
    ///
    /// # Errors
    ///
    /// The voice is unknown, the text is empty, or the model fails.
    pub fn speak(&self, text: &str, how: &Saying, mut on_audio: impl FnMut(&[f32]) -> bool) -> Result<bool> {
        let options = SpeechOptions {
            voice: how.voice.clone(),
            temperature: how.temperature,
            seed: how.seed,
            max_tokens_per_chunk: how.max_tokens,
            ..SpeechOptions::default()
        };
        // dropping the stream ends its threads and waits for them
        for audio in self.0.stream_with(text, &options).map_err(failed)? {
            if !on_audio(&audio.map_err(failed)?) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// The checkpoint's config. It is read as a JSON value first, not with ptts's own reader: its conditioners are a tagged enum,
/// whose floats serde cannot take straight from a text when serde_json keeps numbers as written, as it does in this workspace.
fn config(path: &Path) -> Result<ptts::tts_model::TTSConfig> {
    let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|why| Error::format(path, why))?;
    serde_json::from_value(value).map_err(|why| Error::format(path, why))
}

fn failed(why: ptts::Error) -> Error {
    Error::invalid("Phonon", why)
}
