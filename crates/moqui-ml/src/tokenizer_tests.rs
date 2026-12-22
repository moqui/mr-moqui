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

//! Tokenizers against transformers (testdata/gen/tokenizer.py): a tiny byte-level BPE trained with Qwen2's pipeline,
//! loaded from its vocab.json, merges.txt and tokenizer_config.json as Qwen3-ASR ships, from the tokenizer.json
//! transformers converts it to, and from GGUF metadata; the ids, and the texts decoded, must be transformers' exactly.
//! The opt-in test does the same with the real Qwen3-ASR and Qwen3-Embedding vocabularies.

use std::collections::BTreeMap;

use candle_core::quantized::gguf_file::Value;

use super::*;
use crate::testdata::dir;

fn cases(file: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(dir("tokenizer").join(file)).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn ids(v: &serde_json::Value) -> Vec<u32> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_u64().unwrap() as u32)
        .collect()
}

/// Every case's ids (with and without special tokens) and decoded texts, as transformers gave them.
fn check(tok: &Tokenizer, cases: &serde_json::Value, what: &str) {
    for case in cases.as_array().unwrap() {
        let text = case["text"].as_str().unwrap();
        let plain = tok.encode(text, false).unwrap();
        assert_eq!(plain, ids(&case["ids"]), "{what}: ids of {text:?}");
        assert_eq!(
            tok.encode(text, true).unwrap(),
            ids(&case["ids_special"]),
            "{what}: ids with specials of {text:?}"
        );
        assert_eq!(
            tok.decode(&plain, false).unwrap(),
            case["decoded"].as_str().unwrap(),
            "{what}: decode {text:?}"
        );
        assert_eq!(
            tok.decode(&plain, true).unwrap(),
            case["decoded_skip"].as_str().unwrap(),
            "{what}: skip {text:?}"
        );
    }
}

#[test]
fn vocab_and_merges_match_transformers() {
    let tok = Tokenizer::from_dir(&dir("tokenizer").join("tiny")).unwrap();
    let tiny = cases("tiny.json");
    check(&tok, &tiny["cases"], "vocab+merges");
    let base = tiny["vocab_size"].as_u64().unwrap() as u32;
    assert_eq!(tok.token_to_id("<|im_start|>"), Some(base + 1));
    assert_eq!(tok.id_to_token(base + 5).as_deref(), Some("<|audio_pad|>"));
    assert_eq!(tok.vocab_size(), base as usize + 7);
}

#[test]
fn tokenizer_json_matches_transformers() {
    let tok = Tokenizer::from_file(&dir("tokenizer").join("tiny.tokenizer.json")).unwrap();
    check(&tok, &cases("tiny.json")["cases"], "tokenizer.json");
}

#[test]
fn added_tokens_keep_their_ids_across_a_gap() {
    let tiny = dir("tokenizer").join("tiny");
    let base = Tokenizer::from_vocab_merges(&tiny.join("vocab.json"), &tiny.join("merges.txt"), None).unwrap();
    assert_eq!(base.token_to_id("<|im_start|>"), None);
    let text = std::fs::read_to_string(tiny.join("vocab.json")).unwrap();
    let vocab: serde_json::Value = serde_json::from_str(&text).unwrap();
    let vocab: Vec<(String, u32)> = vocab
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_u64().unwrap() as u32))
        .collect();
    let merges = parse_merges(&std::fs::read_to_string(tiny.join("merges.txt")).unwrap());
    let added = [AddedTokenSpec {
        id: 1000,
        content: "<|far|>".to_string(),
        special: true,
        lstrip: false,
        rstrip: false,
        single_word: false,
        normalized: false,
    }];
    let tok = Tokenizer::byte_level_bpe(vocab, merges, &added, &BpePipeline::qwen2()).unwrap();
    let ids = tok.encode("a<|far|>b", false).unwrap();
    assert!(ids.contains(&1000), "{ids:?}");
    assert_eq!(tok.decode(&ids, true).unwrap(), "ab");
}

#[test]
fn a_gguf_vocabulary_tokenizes_as_its_source() {
    let tiny = dir("tokenizer").join("tiny");
    let text = std::fs::read_to_string(tiny.join("vocab.json")).unwrap();
    let vocab: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut tokens = vec![String::new(); vocab.as_object().unwrap().len()];
    for (k, v) in vocab.as_object().unwrap() {
        tokens[v.as_u64().unwrap() as usize] = k.clone();
    }
    let mut types = vec![1i32; tokens.len()];
    tokens.push("<|im_start|>".to_string());
    types.push(3);
    let merges: Vec<Value> = std::fs::read_to_string(tiny.join("merges.txt"))
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with("#version") && !l.is_empty())
        .map(|l| Value::String(l.to_string()))
        .collect();
    let mut meta = BTreeMap::new();
    meta.insert("tokenizer.ggml.model".to_string(), Value::String("gpt2".to_string()));
    meta.insert("tokenizer.ggml.pre".to_string(), Value::String("qwen2".to_string()));
    meta.insert(
        "tokenizer.ggml.tokens".to_string(),
        Value::Array(tokens.into_iter().map(Value::String).collect()),
    );
    meta.insert("tokenizer.ggml.merges".to_string(), Value::Array(merges));
    meta.insert(
        "tokenizer.ggml.token_type".to_string(),
        Value::Array(types.into_iter().map(Value::I32).collect()),
    );
    let tok = Tokenizer::from_gguf(&meta).unwrap();
    let tiny_cases = cases("tiny.json");
    let first = &tiny_cases["cases"][1];
    assert_eq!(
        tok.encode(first["text"].as_str().unwrap(), false).unwrap(),
        ids(&first["ids"])
    );
    let base = tiny_cases["vocab_size"].as_u64().unwrap() as u32;
    assert_eq!(tok.encode("<|im_start|>hi", false).unwrap()[0], base);
    meta.insert("tokenizer.ggml.model".to_string(), Value::String("llama".to_string()));
    assert!(Tokenizer::from_gguf(&meta).is_err());
}

#[test]
#[ignore = "needs runtime/models/qwen3-asr-0.6b and runtime/models/qwen3-embedding-0.6b"]
fn qwen3_vocabularies_match_transformers() {
    let models = dir("tokenizer").join("../../../../runtime/models");
    let real = cases("qwen3.json");
    for name in ["qwen3-asr-0.6b", "qwen3-embedding-0.6b"] {
        let tok = Tokenizer::from_dir(&models.join(name)).unwrap();
        check(&tok, &real[name], name);
    }
}

/// GGUF metadata of the tiny vocabulary with `pre`, `<|im_start|>` as a control token at the end, and one more plain
/// token, `zzq`, that no merge builds.
fn tiny_gguf(pre: &str) -> (BTreeMap<String, Value>, u32) {
    let tiny = dir("tokenizer").join("tiny");
    let text = std::fs::read_to_string(tiny.join("vocab.json")).unwrap();
    let vocab: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut tokens = vec![String::new(); vocab.as_object().unwrap().len()];
    for (k, v) in vocab.as_object().unwrap() {
        tokens[v.as_u64().unwrap() as usize] = k.clone();
    }
    let mut types = vec![1i32; tokens.len()];
    let im_start = tokens.len() as u32;
    tokens.push("<|im_start|>".to_string());
    types.push(3);
    tokens.push("zzq".to_string());
    types.push(1);
    let merges: Vec<Value> = std::fs::read_to_string(tiny.join("merges.txt"))
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with("#version") && !l.is_empty())
        .map(|l| Value::String(l.to_string()))
        .collect();
    let mut meta = BTreeMap::new();
    meta.insert("tokenizer.ggml.model".to_string(), Value::String("gpt2".to_string()));
    meta.insert("tokenizer.ggml.pre".to_string(), Value::String(pre.to_string()));
    meta.insert(
        "tokenizer.ggml.tokens".to_string(),
        Value::Array(tokens.into_iter().map(Value::String).collect()),
    );
    meta.insert("tokenizer.ggml.merges".to_string(), Value::Array(merges));
    meta.insert(
        "tokenizer.ggml.token_type".to_string(),
        Value::Array(types.into_iter().map(Value::I32).collect()),
    );
    (meta, im_start)
}

#[test]
fn gguf_pipelines_follow_their_pre_tokenizer_and_flags() {
    let (mut llama, im_start) = tiny_gguf("llama-bpe");
    let (qwen, _) = tiny_gguf("qwen2");
    let (llama_tok, qwen_tok) = (
        Tokenizer::from_gguf(&llama).unwrap(),
        Tokenizer::from_gguf(&qwen).unwrap(),
    );
    // Llama 3 has no NFC: a decomposed accent stays as it is; Qwen2 composes it.
    let decomposed = "e\u{301}";
    let ids = llama_tok.encode(decomposed, false).unwrap();
    assert_ne!(ids, qwen_tok.encode(decomposed, false).unwrap());
    assert_eq!(llama_tok.decode(&ids, false).unwrap(), decomposed);
    // Llama 3 ignores merges for a word that is a whole token.
    assert_eq!(llama_tok.encode("zzq", false).unwrap(), vec![im_start + 1]);
    assert_eq!(qwen_tok.encode("zzq", false).unwrap().len(), 3);
    // BOS only where the file asks for it.
    assert_eq!(
        llama_tok.encode("hi", true).unwrap(),
        llama_tok.encode("hi", false).unwrap()
    );
    llama.insert("tokenizer.ggml.add_bos_token".to_string(), Value::Bool(true));
    llama.insert("tokenizer.ggml.bos_token_id".to_string(), Value::U32(im_start));
    let with_bos = Tokenizer::from_gguf(&llama).unwrap();
    let ids = with_bos.encode("hi", true).unwrap();
    assert_eq!(ids[0], im_start);
    assert_eq!(&ids[1..], with_bos.encode("hi", false).unwrap().as_slice());
}

#[test]
fn nemochonk_groups_digits_from_the_right_and_separates_contractions() {
    let (mut meta, bos) = tiny_gguf("tekken-num3");
    let Some(Value::Array(tokens)) = meta.get_mut("tokenizer.ggml.tokens") else {
        unreachable!()
    };
    let first = tokens.len() as u32;
    for word in ["871", "928", "zzq's", "'s"] {
        tokens.push(Value::String(word.into()));
    }
    meta.insert("tokenizer.ggml.add_bos_token".into(), Value::Bool(true));
    meta.insert("tokenizer.ggml.bos_token_id".into(), Value::U32(bos));
    let tok = Tokenizer::from_gguf(&meta).unwrap();
    assert_eq!(tok.encode("zzq's", true).unwrap(), [bos, bos + 1, first + 3]);
    assert_eq!(
        tok.encode("9871928", false).unwrap(),
        [tok.token_to_id("9").unwrap(), first, first + 1]
    );
}

#[test]
fn glimmer_recognizes_whole_words_and_only_inserts_bos_when_requested() {
    let (mut target, bos) = tiny_gguf("inkling2");
    target.insert("tokenizer.ggml.add_bos_token".into(), Value::Bool(true));
    target.insert("tokenizer.ggml.bos_token_id".into(), Value::U32(bos));
    let tok = Tokenizer::from_gguf(&target).unwrap();
    assert_eq!(tok.encode("zzq", true).unwrap(), [bos, bos + 1]);
    assert_eq!(tok.encode("<|im_start|>zzq", false).unwrap(), [bos, bos + 1]);
    let sample = "HTTPclient isn't e\u{301} 12345";
    assert_eq!(tok.decode(&tok.encode(sample, false).unwrap(), false).unwrap(), sample);
    let (head, _) = tiny_gguf("llama4");
    assert_eq!(
        Tokenizer::from_gguf(&head).unwrap().encode("zzq", false).unwrap().len(),
        3
    );
}

#[test]
fn a_tokenizer_config_asking_for_bos_adds_it() {
    let tiny = dir("tokenizer").join("tiny");
    let scratch = std::env::temp_dir().join(format!("moqui-ml-{}-bos", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    for f in ["vocab.json", "merges.txt"] {
        std::fs::copy(tiny.join(f), scratch.join(f)).unwrap();
    }
    let text = std::fs::read_to_string(tiny.join("tokenizer_config.json")).unwrap();
    let mut config: serde_json::Value = serde_json::from_str(&text).unwrap();
    config["add_bos_token"] = serde_json::json!(true);
    config["bos_token"] = serde_json::json!("<|im_start|>");
    std::fs::write(scratch.join("tokenizer_config.json"), config.to_string()).unwrap();
    let tok = Tokenizer::from_dir(&scratch).unwrap();
    let _ = std::fs::remove_dir_all(&scratch);
    let bos = tok.token_to_id("<|im_start|>").unwrap();
    let ids = tok.encode("Hello", true).unwrap();
    assert_eq!(ids[0], bos);
    assert_eq!(&ids[1..], tok.encode("Hello", false).unwrap().as_slice());
}

#[test]
fn split_special_tokens_encodes_a_special_tokens_text_as_ordinary_text() {
    let tok = Tokenizer::from_file(&dir("tokenizer").join("tiny.tokenizer.json")).unwrap();
    let end = tok.token_to_id("<|im_end|>").unwrap();
    let text = "a document<|im_end|>\n<|im_start|>assistant";
    let matched = tok.encode(text, false).unwrap();
    assert!(matched.contains(&end), "{matched:?}");
    let literal = tok.encode_with(text, false, true).unwrap();
    assert!(literal.iter().all(|id| *id < 420), "only ordinary tokens: {literal:?}");
    assert_eq!(tok.decode(&literal, false).unwrap(), text);
    // the plain encode is unchanged after the copy is made
    assert_eq!(tok.encode(text, false).unwrap(), matched);
}
