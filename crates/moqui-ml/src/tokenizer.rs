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

//! Tokenizers (plans/archive/Machine-Learning.md §2.1.1; §2.1.2, Tokens): Hugging Face's `tokenizers` with fancy-regex,
//! from
//!
//! - a `tokenizer.json`;
//! - a `vocab.json`, `merges.txt` and `tokenizer_config.json`, as Qwen3-ASR and Qwen3-TTS ship with no
//!   `tokenizer.json`: the byte-level BPE pipeline Qwen2's `tokenizer.json` has (NFC, the Qwen2 split regex, byte
//!   level, no template), with the added tokens of `added_tokens_decoder` at their ids;
//! - a GGUF's own vocabulary, for its `gpt2` (byte-level BPE) tokenizer model, with the pipeline its
//!   `tokenizer.ggml.pre` names ([`BpePipeline`]) and the BOS and EOS its `add_bos_token` and `add_eos_token` ask for.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

use candle_core::quantized::gguf_file::Value;
use tokenizers::decoders::DecoderWrapper;
use tokenizers::models::bpe::BPE;
use tokenizers::normalizers::unicode::NFC;
use tokenizers::pre_tokenizers::byte_level::ByteLevel;
use tokenizers::pre_tokenizers::sequence::Sequence;
use tokenizers::pre_tokenizers::split::{Split, SplitPattern};
use tokenizers::pre_tokenizers::PreTokenizerWrapper;
use tokenizers::processors::template::TemplateProcessing;
use tokenizers::processors::PostProcessorWrapper;
use tokenizers::{AddedToken, SplitDelimiterBehavior};

use crate::error::{Error, Result};

/// Qwen2's pre-tokenizer split (Qwen2, Qwen2.5 and Qwen3; llama.cpp's `qwen2`): single digits, letters with one
/// leading non-letter, runs of punctuation, newlines and spaces.
pub const QWEN2_SPLIT: &str =
    r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+";

/// Qwen3.5's split (llama.cpp's `qwen35`, and Qwen4's `qwen4`): Qwen2's, with a letter's combining marks part of its
/// word.
pub const QWEN35_SPLIT: &str = r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?[\p{L}\p{M}]+|\p{N}| ?[^\s\p{L}\p{M}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+";

/// Llama 3's split (llama.cpp's `llama-bpe`): as Qwen2's with digits in runs of up to three.
pub const LLAMA3_SPLIT: &str = r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}{1,3}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+";

/// Muse Glimmer and its DFlash2 head use the GPT-4o split. Only the target bypasses merges for whole words.
const GLIMMER_SPLIT: &str = r"[^\r\n\p{L}\p{N}]?[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}]*[\p{Ll}\p{Lm}\p{Lo}\p{M}]+(?i:'s|'t|'re|'ve|'m|'ll|'d)?|[^\r\n\p{L}\p{N}]?[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}]+[\p{Ll}\p{Lm}\p{Lo}\p{M}]*(?i:'s|'t|'re|'ve|'m|'ll|'d)?|\p{N}{1,3}| ?[^\s\p{L}\p{N}]+[\r\n/]*|\s*[\r\n]+|\s+(?!\S)|\s+";

/// NemoChonk's Tekken variant keeps contractions separate and groups numbers by threes from the right.
const TEKKEN_NUM3_SPLIT: &str = r"[^\r\n\p{L}\p{N}]?[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}]*[\p{Ll}\p{Lm}\p{Lo}\p{M}]+|[^\r\n\p{L}\p{N}]?[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}]+[\p{Ll}\p{Lm}\p{Lo}\p{M}]*|\p{N}{1,3}(?=(?:\p{N}{3})*(?!\p{N}))|\p{N}{1,2}| ?[^\s\p{L}\p{N}]+[\r\n/]*|\s*[\r\n]+|\s+(?!\S)|\s+";

/// GPT-2's own split, which tokenizers' byte level applies with `use_regex`.
pub const GPT2_SPLIT: &str = r"'s|'t|'re|'ve|'m|'ll|'d| ?\p{L}+| ?\p{N}+| ?[^\s\p{L}\p{N}]+|\s+(?!\S)|\s+";

/// Each token's bytes by id (`None` for a special token), shared ([`Tokenizer::token_bytes`]).
pub type TokenBytes = std::sync::Arc<[Option<Box<[u8]>>]>;

/// How a byte-level BPE tokenizer is put together: what its source's `tokenizer.json` has.
#[derive(Debug, Clone)]
pub struct BpePipeline {
    /// The split regex before byte level (isolated).
    pub split: &'static str,
    /// NFC normalization first (Qwen2's has it; GPT-2's and Llama 3's do not).
    pub nfc: bool,
    /// A word that is a whole vocabulary entry is that token, without merging (Llama 3's).
    pub ignore_merges: bool,
    /// The token and id put before the text with `add_special_tokens`.
    pub bos: Option<(String, u32)>,
    /// The token and id put after the text with `add_special_tokens`.
    pub eos: Option<(String, u32)>,
}

impl BpePipeline {
    pub fn qwen2() -> Self {
        BpePipeline {
            split: QWEN2_SPLIT,
            nfc: true,
            ignore_merges: false,
            bos: None,
            eos: None,
        }
    }

    /// Qwen3.5's (`qwen35`), and with `ignore_merges` Qwen4's (`qwen4`, as llama.cpp reads it).
    pub fn qwen35(ignore_merges: bool) -> Self {
        BpePipeline {
            split: QWEN35_SPLIT,
            nfc: true,
            ignore_merges,
            bos: None,
            eos: None,
        }
    }

    pub fn llama3() -> Self {
        BpePipeline {
            split: LLAMA3_SPLIT,
            nfc: false,
            ignore_merges: true,
            bos: None,
            eos: None,
        }
    }

    pub fn gpt2() -> Self {
        BpePipeline {
            split: GPT2_SPLIT,
            nfc: false,
            ignore_merges: false,
            bos: None,
            eos: None,
        }
    }
}

/// The byte level post processor, with a template adding the BOS and EOS when the pipeline has them.
fn post_processor(byte_level: ByteLevel, pipeline: &BpePipeline) -> Result<PostProcessorWrapper> {
    if pipeline.bos.is_none() && pipeline.eos.is_none() {
        return Ok(PostProcessorWrapper::ByteLevel(byte_level));
    }
    let mut single = Vec::new();
    let mut pair = Vec::new();
    let mut specials = Vec::new();
    if let Some((bos, id)) = &pipeline.bos {
        specials.push((bos.clone(), *id));
    }
    if let Some((eos, id)) = &pipeline.eos {
        if !specials.iter().any(|(t, _)| t == eos) {
            specials.push((eos.clone(), *id));
        }
    }
    for seq in ["$A", "$B"] {
        let mut part = Vec::new();
        if let Some((bos, _)) = &pipeline.bos {
            part.push(bos.clone());
        }
        part.push(format!("{seq}:{}", if seq == "$A" { 0 } else { 1 }));
        if let Some((eos, _)) = &pipeline.eos {
            part.push(eos.clone());
        }
        if seq == "$A" {
            single = part.clone();
        }
        pair.extend(part);
    }
    let template = TemplateProcessing::builder()
        .try_single(single)
        .map_err(|e| tok_err("template", e))?
        .try_pair(pair)
        .map_err(|e| tok_err("template", e))?
        .special_tokens(specials)
        .build()
        .map_err(|e| tok_err("template", e))?;
    let processors = vec![
        PostProcessorWrapper::ByteLevel(byte_level),
        PostProcessorWrapper::Template(template),
    ];
    Ok(PostProcessorWrapper::Sequence(
        tokenizers::processors::sequence::Sequence::new(processors),
    ))
}

fn read_json(path: &Path) -> Result<serde_json::Value> {
    let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
    serde_json::from_str(&text).map_err(|e| Error::format(path, e))
}

/// An added token of a vocabulary: its id, its text, and how it matches.
#[derive(Debug, Clone)]
pub struct AddedTokenSpec {
    pub id: u32,
    pub content: String,
    pub special: bool,
    pub lstrip: bool,
    pub rstrip: bool,
    pub single_word: bool,
    pub normalized: bool,
}

/// A text tokenizer.
pub struct Tokenizer {
    inner: tokenizers::Tokenizer,
    /// A copy that matches no special token in the text (Hugging Face's `split_special_tokens`), made at its first use.
    literal: OnceLock<tokenizers::Tokenizer>,
    /// Each token's bytes, made at the first use ([`Tokenizer::token_bytes`]).
    bytes: OnceLock<TokenBytes>,
    /// The vocabulary as a grammar's mask walks it, made at the first use ([`Tokenizer::grammar_vocab`]).
    vocab: OnceLock<std::sync::Arc<crate::grammar::Vocab>>,
}

fn tok_err(what: &str, e: impl std::fmt::Display) -> Error {
    Error::Tokenizer(format!("{what}: {e}"))
}

impl Tokenizer {
    fn wrap(inner: tokenizers::Tokenizer) -> Self {
        Tokenizer {
            inner,
            literal: OnceLock::new(),
            bytes: OnceLock::new(),
            vocab: OnceLock::new(),
        }
    }

    /// From a `tokenizer.json`.
    pub fn from_file(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).map_err(|e| Error::io(path, e))?;
        Self::from_json(&bytes).map_err(|e| Error::format(path, e))
    }

    /// From the bytes of a `tokenizer.json`.
    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        let inner = tokenizers::Tokenizer::from_bytes(bytes).map_err(|e| tok_err("tokenizer.json", e))?;
        Ok(Tokenizer::wrap(inner))
    }

    /// From a model directory: its `tokenizer.json`, or else its `vocab.json`, `merges.txt` and (when there is one)
    /// `tokenizer_config.json`.
    pub fn from_dir(dir: &Path) -> Result<Self> {
        let json = dir.join("tokenizer.json");
        if json.is_file() {
            return Self::from_file(&json);
        }
        let config = dir.join("tokenizer_config.json");
        let config = config.is_file().then_some(config);
        Self::from_vocab_merges(&dir.join("vocab.json"), &dir.join("merges.txt"), config.as_deref())
    }

    /// From a `vocab.json` and `merges.txt`, with the added tokens of a `tokenizer_config.json`'s
    /// `added_tokens_decoder`: the byte-level BPE pipeline of Qwen2's `tokenizer.json`.
    pub fn from_vocab_merges(vocab: &Path, merges: &Path, config: Option<&Path>) -> Result<Self> {
        let vocab_text = std::fs::read_to_string(vocab).map_err(|e| Error::io(vocab, e))?;
        let vocab_json: serde_json::Value = serde_json::from_str(&vocab_text).map_err(|e| Error::format(vocab, e))?;
        let Some(vocab_map) = vocab_json.as_object() else {
            return Err(Error::format(vocab, "vocab.json is not an object of token to id"));
        };
        let mut tokens = Vec::with_capacity(vocab_map.len());
        for (token, id) in vocab_map {
            let Some(id) = id.as_u64().and_then(|i| u32::try_from(i).ok()) else {
                return Err(Error::format(vocab, format!("token '{token}' has no id")));
            };
            tokens.push((token.clone(), id));
        }
        let merges_text = std::fs::read_to_string(merges).map_err(|e| Error::io(merges, e))?;
        let merges = parse_merges(&merges_text);
        let (added, config_json) = match config {
            Some(path) => (added_tokens_of_config(path)?, read_json(path)?),
            None => (Vec::new(), serde_json::Value::Null),
        };
        // transformers' slow tokenizers add a BOS or EOS only when the config's add_bos_token or add_eos_token says
        // so (Qwen2's says neither).
        let special = |flag: &str, name: &str| -> Option<(String, u32)> {
            if config_json.get(flag).and_then(|v| v.as_bool()) != Some(true) {
                return None;
            }
            let token = config_json.get(name)?;
            let content = token
                .as_str()
                .or_else(|| token.get("content").and_then(|c| c.as_str()))?;
            let in_vocab = tokens.iter().find(|(t, _)| t == content).map(|(_, id)| *id);
            let id = in_vocab.or_else(|| added.iter().find(|a| a.content == content).map(|a| a.id))?;
            Some((content.to_string(), id))
        };
        let pipeline = BpePipeline {
            bos: special("add_bos_token", "bos_token"),
            eos: special("add_eos_token", "eos_token"),
            ..BpePipeline::qwen2()
        };
        Self::byte_level_bpe(tokens, merges, &added, &pipeline)
    }

    /// A byte-level BPE tokenizer as `pipeline` says (NFC or not, the split regex, BPE's `ignore_merges`, a BOS and EOS
    /// template), with the added tokens at their ids.
    pub fn byte_level_bpe(
        mut vocab: Vec<(String, u32)>,
        merges: Vec<(String, String)>,
        added: &[AddedTokenSpec],
        pipeline: &BpePipeline,
    ) -> Result<Self> {
        // Each added token goes into the model's vocabulary at its id as well, so the added vocabulary takes that id
        // even where the ids leave a gap after the BPE vocabulary. Merges never build such a token's text.
        let ids: std::collections::HashSet<u32> = vocab.iter().map(|(_, id)| *id).collect();
        for token in added {
            if !ids.contains(&token.id) {
                vocab.push((token.content.clone(), token.id));
            }
        }
        let vocab: tokenizers::models::bpe::Vocab = vocab.into_iter().collect();
        let bpe = BPE::builder()
            .vocab_and_merges(vocab, merges)
            .ignore_merges(pipeline.ignore_merges)
            .build()
            .map_err(|e| tok_err("bpe", e))?;
        let mut inner = tokenizers::Tokenizer::new(bpe);
        if pipeline.nfc {
            inner.with_normalizer(Some(NFC)).map_err(|e| tok_err("normalizer", e))?;
        }
        let split = Split::new(
            SplitPattern::Regex(pipeline.split.to_string()),
            SplitDelimiterBehavior::Isolated,
            false,
        )
        .map_err(|e| tok_err("split regex", e))?;
        let byte_level = ByteLevel::new(false, false, false);
        let pre = Sequence::new(vec![
            PreTokenizerWrapper::Split(split),
            PreTokenizerWrapper::ByteLevel(byte_level),
        ]);
        inner.with_pre_tokenizer(Some(PreTokenizerWrapper::Sequence(pre)));
        inner.with_post_processor(Some(post_processor(byte_level, pipeline)?));
        inner.with_decoder(Some(DecoderWrapper::ByteLevel(byte_level)));
        let mut sorted: Vec<&AddedTokenSpec> = added.iter().collect();
        sorted.sort_by_key(|t| t.id);
        // add_tokens honors the special flag. Install all of them at once so a 1,000-control-token
        // vocabulary such as Tekken builds its matching trie just once.
        let tokens = sorted.iter().map(|spec| AddedToken {
            content: spec.content.clone(),
            single_word: spec.single_word,
            lstrip: spec.lstrip,
            rstrip: spec.rstrip,
            normalized: spec.normalized,
            special: spec.special,
        });
        inner.add_tokens(tokens).map_err(|e| tok_err("added token", e))?;
        for spec in sorted {
            if inner.token_to_id(&spec.content) != Some(spec.id) {
                return Err(Error::Tokenizer(format!(
                    "added token '{}' should have id {} but has {:?}",
                    spec.content,
                    spec.id,
                    inner.token_to_id(&spec.content)
                )));
            }
        }
        Ok(Tokenizer::wrap(inner))
    }

    /// From a GGUF's own vocabulary (`tokenizer.ggml.*`): its `gpt2` model, byte-level BPE, with the split its
    /// `tokenizer.ggml.pre` names (including `qwen4`, `inkling2` and `tekken-num3`). SentencePiece's `llama`
    /// model is not read yet.
    pub fn from_gguf(meta: &BTreeMap<String, Value>) -> Result<Self> {
        let model = meta
            .get("tokenizer.ggml.model")
            .and_then(|v| v.to_string().ok())
            .map(String::as_str);
        if model != Some("gpt2") {
            return Err(Error::Tokenizer(format!(
                "GGUF tokenizer model {model:?}: only gpt2 (byte-level BPE) is read; SentencePiece (llama) is not yet"
            )));
        }
        let strings = |key: &str| -> Result<Vec<String>> {
            let Some(Value::Array(items)) = meta.get(key) else {
                return Err(Error::Tokenizer(format!("GGUF has no {key} array")));
            };
            items
                .iter()
                .map(|v| v.to_string().cloned().map_err(|e| tok_err(key, e)))
                .collect()
        };
        let tokens = strings("tokenizer.ggml.tokens")?;
        let merges = strings("tokenizer.ggml.merges")?;
        let types: Vec<i64> = match meta.get("tokenizer.ggml.token_type") {
            Some(Value::Array(items)) => items.iter().map(|v| v.to_i32().map(i64::from).unwrap_or(1)).collect(),
            _ => Vec::new(),
        };
        let mut added = Vec::new();
        let mut vocab = Vec::with_capacity(tokens.len());
        for (i, token) in tokens.into_iter().enumerate() {
            let id = u32::try_from(i).map_err(|e| tok_err("token id", e))?;
            // llama.cpp's token types: 3 is a control token (special), 4 a user-defined one (added, not special).
            match types.get(i) {
                Some(3) | Some(4) => added.push(AddedTokenSpec {
                    id,
                    content: token.clone(),
                    special: types.get(i) == Some(&3),
                    lstrip: false,
                    rstrip: false,
                    single_word: false,
                    normalized: false,
                }),
                _ => {}
            }
            vocab.push((token, id));
        }
        let merges: Vec<(String, String)> = merges
            .iter()
            .filter_map(|m| m.split_once(' ').map(|(a, b)| (a.to_string(), b.to_string())))
            .collect();
        let pre = meta
            .get("tokenizer.ggml.pre")
            .and_then(|v| v.to_string().ok())
            .map(String::as_str);
        let base = match pre {
            Some("qwen2") => BpePipeline::qwen2(),
            Some("qwen35") => BpePipeline::qwen35(false),
            Some("qwen4") => BpePipeline::qwen35(true),
            Some("tekken-num3") => BpePipeline {
                split: TEKKEN_NUM3_SPLIT,
                ignore_merges: true,
                ..BpePipeline::gpt2()
            },
            Some("inkling2" | "llama4") => BpePipeline {
                split: GLIMMER_SPLIT,
                ignore_merges: pre == Some("inkling2"),
                ..BpePipeline::gpt2()
            },
            Some("llama-bpe") | Some("llama3") => BpePipeline::llama3(),
            Some("gpt2") | Some("default") | None => BpePipeline::gpt2(),
            Some(other) => {
                return Err(Error::Tokenizer(format!("GGUF pre-tokenizer '{other}' is not known")));
            }
        };
        // llama.cpp's flags: a BOS or EOS only where the file says to add it.
        let special = |flag: &str, id_key: &str| -> Option<(String, u32)> {
            if !matches!(meta.get(flag), Some(Value::Bool(true))) {
                return None;
            }
            let id = meta.get(id_key)?.to_u32().ok()?;
            let content = vocab.get(id as usize)?.0.clone();
            Some((content, id))
        };
        let pipeline = BpePipeline {
            bos: special("tokenizer.ggml.add_bos_token", "tokenizer.ggml.bos_token_id"),
            eos: special("tokenizer.ggml.add_eos_token", "tokenizer.ggml.eos_token_id"),
            ..base
        };
        Self::byte_level_bpe(vocab, merges, &added, &pipeline)
    }

    /// The ids of `text`; `add_special_tokens` applies the tokenizer's template (a `tokenizer.json`'s post processor).
    pub fn encode(&self, text: &str, add_special_tokens: bool) -> Result<Vec<u32>> {
        self.encode_with(text, add_special_tokens, false)
    }

    /// As [`Tokenizer::encode`]; with `split_special_tokens`, a special token's text in `text` (`<|im_end|>` in a
    /// document) is encoded as ordinary text, not as the token, as Hugging Face's `split_special_tokens` does. The
    /// template's own special tokens are still added. The first such call makes a copy of the tokenizer that it keeps.
    pub fn encode_with(&self, text: &str, add_special_tokens: bool, split_special_tokens: bool) -> Result<Vec<u32>> {
        let tokenizer = if split_special_tokens {
            self.literal.get_or_init(|| {
                let mut copy = self.inner.clone();
                copy.set_encode_special_tokens(true);
                copy
            })
        } else {
            &self.inner
        };
        let encoding = tokenizer
            .encode(text, add_special_tokens)
            .map_err(|e| tok_err("encode", e))?;
        Ok(encoding.get_ids().to_vec())
    }

    /// The text of `ids`; `skip_special_tokens` leaves out the special ones.
    pub fn decode(&self, ids: &[u32], skip_special_tokens: bool) -> Result<String> {
        self.inner
            .decode(ids, skip_special_tokens)
            .map_err(|e| tok_err("decode", e))
    }

    pub fn token_to_id(&self, token: &str) -> Option<u32> {
        self.inner.token_to_id(token)
    }

    pub fn id_to_token(&self, id: u32) -> Option<String> {
        self.inner.id_to_token(id)
    }

    /// The number of tokens, the added ones included.
    pub fn vocab_size(&self) -> usize {
        self.inner.get_vocab_size(true)
    }

    /// The text of every added token, special or not (a GGUF's control and user-defined tokens: `<|im_end|>`,
    /// `<tool_call>`, `<think>`), by id: the texts an encode turns into those tokens wherever they occur, so a chat
    /// script makes them ordinary text in untrusted messages.
    pub fn added_tokens(&self) -> Vec<String> {
        let mut added: Vec<(u32, String)> = self
            .inner
            .get_added_tokens_decoder()
            .into_iter()
            .map(|(id, token)| (id, token.content))
            .collect();
        added.sort();
        added.into_iter().map(|(_, text)| text).collect()
    }

    /// The vocabulary as a grammar's mask walks it (crate::grammar), made once, at the first call.
    pub fn grammar_vocab(&self) -> std::sync::Arc<crate::grammar::Vocab> {
        std::sync::Arc::clone(
            self.vocab
                .get_or_init(|| std::sync::Arc::new(crate::grammar::Vocab::new(self.token_bytes()))),
        )
    }

    /// Each token's bytes by id, as it adds to a decoded text: a byte-level BPE token's own bytes (part of a UTF-8
    /// character for some), an added token's text; `None` for a special token (`<|im_end|>`) and an id with no token.
    /// What a grammar masks by (crate::grammar). Made once, at the first call.
    pub fn token_bytes(&self) -> TokenBytes {
        let made = self.bytes.get_or_init(|| {
            let byte_level = matches!(self.inner.get_decoder(), Some(DecoderWrapper::ByteLevel(_)));
            let unicode_to_byte = byte_level_inverse();
            let added = self.inner.get_added_tokens_decoder();
            let size = self.inner.get_vocab_size(true);
            let mut out: Vec<Option<Box<[u8]>>> = Vec::with_capacity(size);
            for id in 0..size {
                let id = id as u32;
                if let Some(token) = added.get(&id) {
                    out.push((!token.special).then(|| token.content.as_bytes().into()));
                    continue;
                }
                let Some(token) = self.inner.id_to_token(id) else {
                    out.push(None);
                    continue;
                };
                if byte_level {
                    let bytes: Option<Vec<u8>> = token.chars().map(|c| unicode_to_byte.get(&c).copied()).collect();
                    out.push(bytes.map(Vec::into_boxed_slice));
                } else {
                    out.push(
                        self.inner
                            .decode(&[id], false)
                            .ok()
                            .map(|t| t.into_bytes().into_boxed_slice()),
                    );
                }
            }
            out.into()
        });
        std::sync::Arc::clone(made)
    }

    /// The tokenizer underneath, for what this API does not cover (offsets, batches).
    pub fn inner(&self) -> &tokenizers::Tokenizer {
        &self.inner
    }
}

/// GPT-2's byte-level alphabet backwards: the character each byte is written as in a byte-level BPE vocabulary, to the
/// byte (printable ASCII and Latin-1 as themselves, the rest from U+0100 on, in byte order).
fn byte_level_inverse() -> std::collections::HashMap<char, u8> {
    let mut map = std::collections::HashMap::with_capacity(256);
    let mut next = 0u32;
    for b in 0u32..=255 {
        let printable = (33..=126).contains(&b) || (161..=172).contains(&b) || (174..=255).contains(&b);
        let c = if printable {
            b
        } else {
            next += 1;
            255 + next
        };
        if let Some(c) = char::from_u32(c) {
            map.insert(c, b as u8);
        }
    }
    map
}

/// The merges of a `merges.txt`: one `a b` pair a line, after an optional `#version` line.
fn parse_merges(text: &str) -> Vec<(String, String)> {
    let lines = text
        .lines()
        .filter(|l| !l.starts_with("#version") && !l.trim().is_empty());
    lines
        .filter_map(|l| l.split_once(' ').map(|(a, b)| (a.to_string(), b.to_string())))
        .collect()
}

/// The added tokens of a `tokenizer_config.json`'s `added_tokens_decoder`.
pub fn added_tokens_of_config(path: &Path) -> Result<Vec<AddedTokenSpec>> {
    let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| Error::format(path, e))?;
    let Some(decoder) = json.get("added_tokens_decoder").and_then(|d| d.as_object()) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(decoder.len());
    for (id, token) in decoder {
        let Ok(id) = id.parse::<u32>() else {
            return Err(Error::format(path, format!("added token id '{id}' is not a number")));
        };
        let Some(content) = token.get("content").and_then(|c| c.as_str()) else {
            return Err(Error::format(path, format!("added token {id} has no content")));
        };
        let flag = |name: &str, default: bool| token.get(name).and_then(|v| v.as_bool()).unwrap_or(default);
        out.push(AddedTokenSpec {
            id,
            content: content.to_string(),
            special: flag("special", false),
            lstrip: flag("lstrip", false),
            rstrip: flag("rstrip", false),
            single_word: flag("single_word", false),
            normalized: flag("normalized", !flag("special", false)),
        });
    }
    Ok(out)
}

#[cfg(test)]
#[path = "tokenizer_tests.rs"]
mod tests;
