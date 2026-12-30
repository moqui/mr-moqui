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

//! Pocket TTS, Kyutai's text to speech for a weak CPU, on ptts, whose Phonon descends from it. ptts's own one-call API does
//! not take the current checkpoints: they are published without a config (the caller gives it), and their voices are the
//! decoder's attention caches after hearing the voice, not the voice's embedding. So this drives the model's steps, and
//! starts each text from the voice's cache, as Kyutai's own runtime (MIT) does.
//!
//! The text comes prepared, one sentence or a few at a time: `ml/pocket_tts.js` cuts it and ends each sentence.

use std::collections::HashMap;
use std::path::Path;

use candle_core::{DType, Device};
use ptts::flow_lm::{NormalRng, StepInput};
use ptts::plan::{frame_budget, FadeIn};
use ptts::tok::Tok;
use ptts::transformer::{LayerAttentionState, StreamingMHAState, StreamingTransformerState};
use ptts::tts_model::{TTSConfig, TTSModel};
use ptts::Tokenizer;
use xn::{BackendQ, CpuDevice, Tensor, WithDTypeF};

use crate::{Error, Result};

/// The end of speech is not taken before this many frames: with some voices the model gives it before the first word, and
/// a short text would then not be said.
const FRAMES_BEFORE_END: usize = 6;

/// How to say a text.
#[derive(Debug, Clone)]
pub struct Saying {
    pub voice: String,
    pub temperature: f32,
    pub seed: u64,
    /// The frames (80 ms each) still made once the model gives the end of speech.
    pub frames_after_end: usize,
}

/// What a speech came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The model gave the end of speech.
    End,
    /// It gave none within the most frames a text of this length can take.
    MaxFrames,
    /// The caller ended it.
    Stopped,
}

/// A loaded Pocket TTS with its voices.
pub struct Pocket {
    voices: Box<dyn Speaker>,
    tokenizer: Tok,
    sample_rate: usize,
}

impl Pocket {
    /// Loads the checkpoint `weights` of the shape `config` (ptts's `config.json`) with its tokenizer, at 32 bits or, with
    /// `quantized`, its linear weights at 8: less memory, and slower on a CPU with fast 32 bit products.
    ///
    /// # Errors
    ///
    /// The config does not read, or a file is not what it should be.
    pub fn load(weights: &Path, tokenizer: &Path, config: &serde_json::Value, quantized: bool) -> Result<Self> {
        super::share_threads();
        let config: TTSConfig = serde_json::from_value(config.clone())
            .map_err(|why| Error::invalid("PocketTts", format!("config: {why}")))?;
        let voices: Box<dyn Speaker> = if quantized {
            Box::new(Voices::<xn::quantized::Q80F32>::load(weights, tokenizer, &config)?)
        } else {
            Box::new(Voices::<xn::Unquantized<f32, CpuDevice>>::load(
                weights, tokenizer, &config,
            )?)
        };
        Ok(Pocket {
            voices,
            tokenizer: Tok::open(tokenizer).map_err(|why| Error::format(tokenizer, why))?,
            sample_rate: config.mimi.sample_rate,
        })
    }

    pub fn sample_rate(&self) -> usize {
        self.sample_rate
    }

    /// The tokens of a text, by which the caller cuts a long one.
    ///
    /// # Errors
    ///
    /// The tokenizer fails.
    pub fn count_tokens(&self, text: &str) -> Result<usize> {
        Ok(self.tokenizer.encode(text).map_err(failed)?.len())
    }

    /// Adds the voice in `file` as `name`.
    ///
    /// # Errors
    ///
    /// The file holds no voice of this model.
    pub fn add_voice(&mut self, name: &str, file: &Path) -> Result<()> {
        self.voices.add(name, file)
    }

    /// Says `text`, giving `on_audio` each frame's samples as it is made; `false` from it ends the speech.
    ///
    /// # Errors
    ///
    /// The voice is unknown, the text is empty, or the model fails.
    pub fn speak(&self, text: &str, how: &Saying, on_audio: &mut dyn FnMut(&[f32]) -> bool) -> Result<Ended> {
        let tokens = self.tokenizer.encode(text).map_err(failed)?;
        if tokens.is_empty() {
            return Err(Error::invalid("PocketTts.speak", "the text is empty"));
        }
        self.voices.speak(&tokens, how, on_audio)
    }
}

/// [`Voices`] at either weight format.
trait Speaker {
    fn add(&mut self, name: &str, file: &Path) -> Result<()>;
    fn speak(&self, tokens: &[u32], how: &Saying, on_audio: &mut dyn FnMut(&[f32]) -> bool) -> Result<Ended>;
}

struct Voices<Q: BackendQ<B = CpuDevice>> {
    model: TTSModel<Q>,
    layers: usize,
    heads: usize,
    head_dim: usize,
    frame_rate: f64,
    /// Each voice's attention cache, which a text goes on from.
    states: HashMap<String, StreamingTransformerState<Q::T, CpuDevice>>,
}

impl<Q: BackendQ<B = CpuDevice>> Voices<Q> {
    fn load(weights: &Path, tokenizer: &Path, config: &TTSConfig) -> Result<Self> {
        let tensors = ptts::loader::load_weights::<Q>(weights, &xn::CPU).map_err(|why| Error::format(weights, why))?;
        let tokenizer = Tok::open(tokenizer).map_err(|why| Error::format(tokenizer, why))?;
        let model = TTSModel::load(&tensors, Box::new(tokenizer), config, &HashMap::new())
            .map_err(|why| Error::format(weights, why))?;
        let shape = &config.flow_lm;
        Ok(Voices {
            model,
            layers: shape.num_layers,
            heads: shape.num_heads,
            head_dim: shape.d_model / shape.num_heads,
            frame_rate: config.mimi.frame_rate,
            states: HashMap::new(),
        })
    }

    /// The first `used` positions of one half of a cache (its keys, or its values).
    fn cache(&self, values: &[f32], used: usize) -> Result<Tensor<Q::T, CpuDevice>> {
        let values = values.iter().map(|&v| Q::T::from_f32(v)).collect();
        Tensor::from_vec(values, (1, used, self.heads, self.head_dim), &xn::CPU).map_err(failed)
    }
}

impl<Q: BackendQ<B = CpuDevice>> Speaker for Voices<Q> {
    fn add(&mut self, name: &str, file: &Path) -> Result<()> {
        let bad = |why: String| Error::format(file, why);
        let tensors = candle_core::safetensors::load(file, &Device::Cpu).map_err(|why| bad(why.to_string()))?;
        let mut layer_states = Vec::with_capacity(self.layers);
        for layer in 0..self.layers {
            let tensor = |part: &str| {
                let name = format!("transformer.layers.{layer}.self_attn/{part}");
                tensors
                    .get(&name)
                    .ok_or_else(|| bad(format!("not a voice of this model: it has no {name}")))
            };
            // [keys and values, batch, positions, heads, width], filled as far as the offset
            let cache = tensor("cache")?;
            let &[2, 1, positions, heads, width] = cache.dims() else {
                return Err(bad(format!("a cache of {:?}", cache.dims())));
            };
            let read = |e: candle_core::Error| bad(e.to_string());
            let offset = tensor("offset")?.flatten_all().map_err(read)?;
            let offset = offset.to_vec1::<i64>().map_err(read)?.first().copied();
            let used = offset
                .and_then(|used| usize::try_from(used).ok())
                .filter(|used| (1..=positions).contains(used));
            let (Some(used), true) = (used, (heads, width) == (self.heads, self.head_dim)) else {
                return Err(bad(format!(
                    "a cache of {:?} filled to {offset:?}, for a model of {} heads of {}",
                    cache.dims(),
                    self.heads,
                    self.head_dim
                )));
            };
            let cache = cache.to_dtype(DType::F32).and_then(|c| c.flatten_all()).map_err(read)?;
            let cache = cache.to_vec1::<f32>().map_err(read)?;
            let (keys, values) = cache.split_at(positions * heads * width);
            let filled = used * heads * width;
            layer_states.push(LayerAttentionState::FlowLm(StreamingMHAState {
                k_cache: self.cache(&keys[..filled], used)?,
                v_cache: self.cache(&values[..filled], used)?,
                current_end: used,
                ring: None,
            }));
        }
        let state = StreamingTransformerState { layer_states };
        self.states.insert(name.to_string(), state);
        Ok(())
    }

    fn speak(&self, tokens: &[u32], how: &Saying, on_audio: &mut dyn FnMut(&[f32]) -> bool) -> Result<Ended> {
        let voice = self
            .states
            .get(&how.voice)
            .ok_or_else(|| Error::invalid("PocketTts.speak", format!("no voice {:?}", how.voice)))?;
        let heard = match voice.layer_states.first() {
            Some(LayerAttentionState::FlowLm(layer)) => layer.current_end,
            _ => 0,
        };
        let most = frame_budget(tokens.len(), self.frame_rate);
        let mut state = self.model.init_flow_lm_state(1, 1).map_err(failed)?;
        // a copy with room for the text and its frames, so the voice's own cache is never written
        state.flow_lm_state.transformer_state =
            voice.with_seq_budget(heard + tokens.len() + most + 1).map_err(failed)?;
        self.model.prompt_text(&mut state, tokens).map_err(failed)?;
        let mut noise = NormalRng::new(how.temperature, how.seed).map_err(failed)?;
        let mut codec = self.model.init_mimi_state(1).map_err(failed)?;
        let mut fade = FadeIn::new(self.model.sample_rate());
        let mut last: Option<Tensor<Q::T, CpuDevice>> = None;
        let mut end = None;
        for frame in 0..most {
            let input = match &last {
                None => StepInput::Bos { batch: 1 },
                Some(latent) => StepInput::Latent(latent),
            };
            let (latent, is_end) = self
                .model
                .generate_step(&mut state, input, &mut noise)
                .map_err(failed)?;
            if is_end && end.is_none() && frame >= FRAMES_BEFORE_END {
                end = Some(frame);
            }
            if end.is_some_and(|end| frame >= end + how.frames_after_end) {
                return Ok(Ended::End);
            }
            let audio = self.model.decode_latent(&latent, &mut codec).map_err(failed)?;
            let mut audio = audio.to_vec().map_err(failed)?;
            fade.apply(&mut audio);
            if !on_audio(&audio) {
                return Ok(Ended::Stopped);
            }
            last = Some(latent);
        }
        Ok(if end.is_some() { Ended::End } else { Ended::MaxFrames })
    }
}

fn failed(why: xn::Error) -> Error {
    Error::invalid("PocketTts", why)
}
