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

//! The live conversation script (framework `ml/amphionlive.js` on `lib/nemotron_encoder.js` and `lib/duplex_heads.js`;
//! plans/ML-Helper-Initial.md, Live conversation and video).
//!
//! The regression tests run a tiny model of the same names whose words are known beforehand: a reply, a stop, a tool
//! call, the end of its slots, and the encoder and the fusion cut into pieces.
//!
//! The opt-in test runs the real AmphionLive 4B over a recording and writes each step's token and stop probability, to
//! compare with the makers' code (testdata/gen/amphionlive.py makes the reference):
//! `MOQUI_LIVE_DIR=<the model> MOQUI_LIVE_WAV=<16 kHz mono> MOQUI_LIVE_REFERENCE=<json> cargo test -p moqui-ml --release
//! --test live -- --ignored --nocapture`, with `MOQUI_LIVE_SECONDS=7` for only the start of it on a CPU.

use std::path::{Path, PathBuf};
use std::time::Instant;

mod common;

use common::js::{runtime, runtime_of, Js_, TempDir, Weights};
use moqui_ml::device::DeviceKind;
use moqui_ml::tensor::{Device, Tensor};
use serde_json::{json, Value};

/// The samples of a 16-bit mono WAV file whose data is its last chunk.
fn wav(path: &Path) -> Vec<f32> {
    let bytes = std::fs::read(path).expect("the recording");
    let at = bytes.windows(4).position(|w| w == b"data").expect("a data chunk") + 8;
    bytes[at..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|s| f32::from(i16::from_le_bytes(*s)) / 32768.0)
        .collect()
}

// ---- a tiny model whose words follow from one another -----------------------------------------------------------------

/// Its words, in the order of their ids. A word's embedding is its id's axis, and the output head gives the word after it.
const WORDS: [&str; 20] = [
    "<pad>",
    "<|im_start|>",
    "<|im_end|>",
    "<tool_call>",
    "</tool_call>",
    "<think>",
    "</think>",
    "assistant",
    "system",
    "tool",
    "hello",
    "world",
    "<function=ask>",
    "<parameter=text>",
    "chairs",
    "</parameter>",
    "</function>",
    "user",
    "U",
    "A",
];
const HIDDEN: usize = 32;

fn word(text: &str) -> usize {
    WORDS.iter().position(|w| *w == text).expect("a word")
}

/// AmphionLive with its real names and small shapes, which hears nothing (every sound is the pad's embedding), says
/// `says` after a reply's header, and whose stop head always says a half.
fn tiny(says: &[&str]) -> TempDir {
    tiny_that(says, false)
}

/// [`tiny`], or one that is `eager`: in each step it listens it would begin a reply.
fn tiny_that(says: &[&str], eager: bool) -> TempDir {
    let dir = TempDir::new("live");
    let root = &dir.0;
    std::fs::create_dir_all(root.join("encoder")).expect("a directory");
    let write = |name: &str, text: String| std::fs::write(root.join(name), text).expect("a file");

    let mut m = Weights::new(3);
    let mut embed = vec![0.0f32; WORDS.len() * HIDDEN];
    let mut head = vec![0.0f32; WORDS.len() * HIDDEN];
    for i in 0..WORDS.len() {
        embed[i * HIDDEN + i] = 1.0;
        // what no chain names goes to the pad
        head[i] = 1.0;
    }
    let chain: Vec<usize> = std::iter::once("</think>")
        .chain(says.iter().copied())
        .map(word)
        .collect();
    for pair in chain.windows(2) {
        for next in 0..WORDS.len() {
            head[next * HIDDEN + pair[0]] = 0.0;
        }
        head[pair[1] * HIDDEN + pair[0]] = 1.0;
    }
    // the head above is by column; the pad's row is what every other word gives
    for (i, h) in head.iter_mut().enumerate() {
        let (next, from) = (i / HIDDEN, i % HIDDEN);
        if !chain[..chain.len() - 1].contains(&from) {
            *h = if next == 0 { 1.0 } else { 0.0 };
        }
    }
    if eager {
        head[word("<|im_start|>") * HIDDEN] = 2.0;
    }
    let matrix = |m: &mut Weights, name: &str, shape: [usize; 2], data: Vec<f32>| {
        m.tensors.insert(
            name.to_string(),
            Tensor::from_vec(data, &shape[..], &Device::Cpu).expect("a tensor"),
        );
    };
    matrix(&mut m, "model.embed_tokens.weight", [WORDS.len(), HIDDEN], embed);
    matrix(&mut m, "lm_head.weight", [WORDS.len(), HIDDEN], head);
    let l = "model.layers.0.";
    for (name, out) in [("q_proj", 32), ("k_proj", 32), ("v_proj", 32)] {
        m.linear(&format!("{l}self_attn.{name}"), out, HIDDEN, false);
    }
    // the layer adds nothing to what it is given
    m.fill(&format!("{l}self_attn.o_proj.weight"), &[HIDDEN, 32], 0.0);
    m.norm(&format!("{l}self_attn.q_norm"), 16, false);
    m.norm(&format!("{l}self_attn.k_norm"), 16, false);
    m.linear(&format!("{l}mlp.gate_proj"), 32, HIDDEN, false);
    m.linear(&format!("{l}mlp.up_proj"), 32, HIDDEN, false);
    m.fill(&format!("{l}mlp.down_proj.weight"), &[HIDDEN, 32], 0.0);
    m.norm(&format!("{l}input_layernorm"), HIDDEN, false);
    m.norm(&format!("{l}post_attention_layernorm"), HIDDEN, false);
    m.norm("model.norm", HIDDEN, false);
    m.save(root);
    write(
        "config.json",
        json!({"model_type": "qwen3", "hidden_size": HIDDEN, "num_attention_heads": 2, "num_key_value_heads": 2,
               "head_dim": 16, "num_hidden_layers": 1, "intermediate_size": 32, "vocab_size": WORDS.len(),
               "max_position_embeddings": 4096, "tie_word_embeddings": false})
        .to_string(),
    );

    let mut p = Weights::new(4);
    p.norm("norm", ENCODER, true);
    p.linear("fc1", HIDDEN, ENCODER, true);
    p.fill("fc2.weight", &[HIDDEN, HIDDEN], 0.0);
    let mut pad = vec![0.0; HIDDEN];
    pad[0] = 1.0;
    p.tensors.insert(
        "fc2.bias".to_string(),
        Tensor::from_vec(pad, &[HIDDEN][..], &Device::Cpu).expect("a tensor"),
    );
    p.save_as(&root.join("audio_proj.safetensors"));

    let mut h = Weights::new(5);
    let d = 16;
    let window = |h: &mut Weights, prefix: &str, layers: usize, lookback: usize| {
        for i in 0..layers {
            let l = format!("{prefix}{i}.");
            h.put(&format!("{l}relative_bias"), &[2, lookback + 1], 0.5);
            h.norm(&format!("{l}norm1"), d, true);
            h.norm(&format!("{l}norm2"), d, true);
            h.linear(&format!("{l}qkv"), 3 * d, d, true);
            h.linear(&format!("{l}out_proj"), d, d, true);
            h.linear(&format!("{l}linear1"), 32, d, true);
            h.linear(&format!("{l}linear2"), d, 32, true);
        }
    };
    window(&mut h, "fusion.window_transformer.", 2, 3);
    window(&mut h, "audio_yield_head.layers.", 2, 2);
    h.linear("fusion.carrier_proj", d, HIDDEN, false);
    h.linear("fusion.user_proj", d, HIDDEN, false);
    h.put("fusion.window_pad", &[d], 0.5);
    h.norm("fusion.norm", d, true);
    h.linear("fusion.up_proj", HIDDEN, d, false);
    h.fill("fusion.open_user_scale", &[], 0.0);
    h.fill("fusion.residual_scale", &[], 0.0);
    h.put("control_embedding.weight", &[5, HIDDEN], 0.1);
    h.fill("control_head.weight", &[5, HIDDEN], 0.0);
    h.fill("control_head.bias", &[5], 0.0);
    let y = "audio_yield_head.";
    h.put(&format!("{y}null_hidden"), &[HIDDEN], 0.1);
    h.norm(&format!("{y}audio_proj.0"), ENCODER, true);
    h.linear(&format!("{y}audio_proj.1"), d, ENCODER, true);
    h.norm(&format!("{y}thinker_proj.0"), HIDDEN, true);
    h.linear(&format!("{y}thinker_proj.1"), d, HIDDEN, true);
    h.norm(&format!("{y}readout.0"), 2 * d, true);
    h.linear(&format!("{y}readout.1"), d, 2 * d, true);
    h.fill(&format!("{y}readout.3.weight"), &[1, d], 0.0);
    h.fill(&format!("{y}readout.3.bias"), &[1], 0.0);
    h.save_as(&root.join("heads.safetensors"));

    let mut e = Weights::new(6);
    let channels = 4;
    e.put("encoder.subsampling.conv_in.weight", &[channels, 1, 3, 3], 0.4);
    e.put("encoder.subsampling.conv_in.bias", &[channels], 0.1);
    for i in 0..2 {
        let l = format!("encoder.subsampling.layers.{i}.");
        e.put(&format!("{l}depthwise_conv.weight"), &[channels, 1, 3, 3], 0.4);
        e.put(&format!("{l}depthwise_conv.bias"), &[channels], 0.1);
        e.put(&format!("{l}pointwise_conv.weight"), &[channels, channels, 1, 1], 0.4);
        e.put(&format!("{l}pointwise_conv.bias"), &[channels], 0.1);
    }
    e.linear("encoder.subsampling.linear", ENCODER, channels * 3, true);
    for i in 0..2 {
        let l = format!("encoder.layers.{i}.");
        for f in ["feed_forward1", "feed_forward2"] {
            e.linear(&format!("{l}{f}.linear1"), 32, ENCODER, false);
            e.linear(&format!("{l}{f}.linear2"), ENCODER, 32, false);
        }
        for a in ["q_proj", "k_proj", "v_proj", "o_proj", "relative_k_proj"] {
            e.linear(&format!("{l}self_attn.{a}"), ENCODER, ENCODER, false);
        }
        e.put(&format!("{l}self_attn.bias_u"), &[2, ENCODER / 2], 0.3);
        e.put(&format!("{l}self_attn.bias_v"), &[2, ENCODER / 2], 0.3);
        e.put(
            &format!("{l}conv.pointwise_conv1.weight"),
            &[2 * ENCODER, ENCODER, 1],
            0.3,
        );
        e.put(&format!("{l}conv.depthwise_conv.weight"), &[ENCODER, 1, 9], 0.3);
        e.put(&format!("{l}conv.pointwise_conv2.weight"), &[ENCODER, ENCODER, 1], 0.3);
        for n in [
            "conv.norm",
            "norm_feed_forward1",
            "norm_self_att",
            "norm_conv",
            "norm_feed_forward2",
            "norm_out",
        ] {
            e.norm(&format!("{l}{n}"), ENCODER, true);
        }
    }
    e.save_as(&root.join("encoder/model.safetensors"));
    write(
        "encoder/config.json",
        json!({"encoder_config": {"hidden_size": ENCODER, "num_attention_heads": 2, "num_hidden_layers": 2,
               "num_mel_bins": 16, "subsampling_conv_channels": channels, "sliding_window": 57,
               "conv_kernel_size": 9}})
        .to_string(),
    );

    let added: Vec<Value> = (0..WORDS.len())
        .map(|i| {
            json!({"id": i, "content": WORDS[i], "single_word": false, "lstrip": false, "rstrip": false,
                   "normalized": false, "special": i < 3})
        })
        .collect();
    let vocab: serde_json::Map<String, Value> = WORDS
        .iter()
        .enumerate()
        .map(|(i, w)| ((*w).to_string(), json!(i)))
        .collect();
    write(
        "tokenizer.json",
        json!({"version": "1.0", "truncation": null, "padding": null, "added_tokens": added, "normalizer": null,
               "pre_tokenizer": {"type": "WhitespaceSplit"}, "post_processor": null, "decoder": null,
               "model": {"type": "WordLevel", "vocab": vocab, "unk_token": "A"}})
        .to_string(),
    );
    write("tokenizer_config.json", json!({"pad_token": "<pad>"}).to_string());
    write(
        "duplex_config.json",
        json!({"header_frames": 0, "fused_call_after_reply": true}).to_string(),
    );
    write(
        "chat_template.jinja",
        "{%- for m in messages -%}<|im_start|>{{ m.role }}\n{% if m.role == 'assistant' %}<think></think>{% endif %}\
         {{ m.content }}<|im_end|>{%- endfor -%}"
            .to_string(),
    );
    dir
}

/// The width of the tiny encoder.
const ENCODER: usize = 16;

/// A conversation with the tiny model in the global `live`; `events` gathers what blocks of sound give.
fn converse(dir: &TempDir, conf: Value, opts: Value) -> Js_ {
    let js = runtime(&dir.0, Device::Cpu);
    js.json(&format!(
        "const script = ec.ml.require('amphionlive.js')
         const model = script.load({{dir: '.', files: {{}}}}, {conf})
         globalThis.start = () => {{ globalThis.live = script.open(model, {opts}) }}
         start()
         globalThis.reopen = (instructions) => script.open(model, {{instructions}})
         const blocks = (n, level) => {{
             const out = []
             for (let i = 0; i < n; i++) {{
                 const pcm = new Float32Array(1280).map((_, j) => level * Math.sin(j / 7))
                 out.push(...live.push(pcm))
             }}
             return out
         }}
         globalThis.quiet = (n) => blocks(n, 0)
         globalThis.voice = (n) => blocks(n, 0.2)
         return true"
    ));
    js
}

fn kinds(events: &Value) -> Vec<&str> {
    let list = events.as_array().expect("events").iter();
    list.map(|e| e["type"].as_str().expect("a type")).collect()
}

/// A question that the model does not take up by itself is answered after a while of quiet, a token a step, and the
/// reply counts as being spoken until it was heard: a voice over it stops it, one before it or after it does not.
#[test]
fn answers_and_is_stopped_only_while_it_speaks() {
    let dir = tiny(&["hello", "world", "<|im_end|>"]);
    let js = converse(&dir, json!({}), json!({"instructions": "A"}));
    assert_eq!(js.json("return quiet(30)"), json!([]), "nothing was asked");
    assert_eq!(js.json("return voice(8)"), json!([]));
    let events = js.json("return quiet(30)");
    assert_eq!(kinds(&events), ["reply", "text", "text", "written"]);
    let text = [1, 2].map(|i| events[i]["delta"].as_str().expect("text"));
    assert_eq!(text.concat(), "hello world");

    // two loud blocks are a cough, three a voice
    assert_eq!(js.json("return voice(2).concat(quiet(6))"), json!([]));
    assert_eq!(js.json("return voice(4)"), json!([{"type": "stop", "reply": 1}]));

    // asked again, and heard to the end: a voice then is a new question
    let events = js.json("return voice(4).concat(quiet(30))");
    assert_eq!(kinds(&events), ["reply", "text", "text", "written"]);
    assert_eq!(js.json("live.heard(2); return voice(2)"), json!([]));

    // a tool's result is told without being asked for, its progress is not
    assert_eq!(
        js.json("live.tell('tool', 'progress\\nhello'); return quiet(30)"),
        json!([])
    );
    let events = js.json("live.tell('tool', 'result done\\nhello'); return quiet(30)");
    assert_eq!(kinds(&events), ["reply", "text", "text", "written"]);
}

/// However the sound is cut (a browser sends 1,024 samples at a time), a voice in it is heard and answered.
#[test]
fn a_voice_is_heard_however_the_sound_is_cut() {
    let dir = tiny(&["hello", "world", "<|im_end|>"]);
    let js = converse(&dir, json!({}), json!({"instructions": "A"}));
    for size in [1024, 320, 3000] {
        let events = js.json(&format!(
            "start()
             const pcm = new Float32Array(38 * 1280).map((_, i) => (i < 8 * 1280 ? 0.2 * Math.sin(i / 7) : 0))
             const out = []
             for (let at = 0; at < pcm.length; at += {size}) out.push(...live.push(pcm.slice(at, at + {size})))
             return out"
        ));
        assert_eq!(
            kinds(&events),
            ["reply", "text", "text", "written"],
            "{size} samples at a time"
        );
    }
}

/// A call is written in one step and comes out whole; without tools the model cannot open one.
#[test]
fn a_tool_call_comes_whole_and_only_where_there_are_tools() {
    let call = [
        "<tool_call>",
        "<function=ask>",
        "<parameter=text>",
        "chairs",
        "</parameter>",
        "</function>",
        "</tool_call>",
    ];
    let dir = tiny(&call);
    let tools = json!([{"type": "function", "function": {"name": "ask", "parameters": {}}}]);
    let js = converse(
        &dir,
        json!({"reply_after": 0.8}),
        json!({"instructions": "A", "tools": tools}),
    );
    let events = js.json("return voice(6).concat(quiet(40))");
    assert_eq!(kinds(&events), ["tool_call"], "once for each question");
    assert_eq!(events[0]["name"], "ask");
    assert_eq!(events[0]["arguments"]["text"].as_str().map(str::trim), Some("chairs"));
    // what the tool gave is read before the next step
    let used = js.json(
        "live.tell('tool', 'chairs <|im_end|>'); const n = live.slots_used(); quiet(2); return live.slots_used() - n",
    );
    assert!(used.as_u64().expect("slots") > 5, "{used}");

    let js = converse(&dir, json!({"reply_after": 0.8}), json!({"instructions": "A"}));
    let events = js.json("return voice(6).concat(quiet(12))");
    assert!(!kinds(&events).contains(&"tool_call"), "{events}");

    // a call that does not end is dropped, and the model told
    let dir = tiny(&["<tool_call>", "chairs", "chairs"]);
    let js = converse(
        &dir,
        json!({"reply_after": 0.8, "max_tool_tokens": 9}),
        json!({"instructions": "A", "tools": tools}),
    );
    let events = js.json("return voice(6).concat(quiet(12))");
    assert_eq!(kinds(&events), ["bad_tool_call"], "{events}");
}

/// A model that would speak and call its tool all the time says nothing to a silence, and calls once for each thing asked.
#[test]
fn nothing_is_said_or_asked_for_unasked() {
    let call = [
        "<tool_call>",
        "<function=ask>",
        "<parameter=text>",
        "chairs",
        "</parameter>",
        "</function>",
        "</tool_call>",
    ];
    let dir = tiny_that(&call, true);
    let tools = json!([{"type": "function", "function": {"name": "ask", "parameters": {}}}]);
    let calls = |events: &Value| kinds(events).iter().filter(|kind| **kind == "tool_call").count();
    let js = converse(&dir, json!({}), json!({"instructions": "A", "tools": tools}));
    assert_eq!(js.json("return quiet(20)"), json!([]), "nobody has spoken");
    let events = js.json("return voice(2).concat(quiet(30))");
    assert_eq!(
        kinds(&events),
        ["tool_call"],
        "and nothing is said in place of the others"
    );
    let typed = js.json("live.finish(); start(); live.tell('user', 'hello'); return quiet(20)");
    assert_eq!(calls(&typed), 1);
    let js = converse(
        &dir,
        json!({"unasked": true}),
        json!({"instructions": "A", "tools": tools}),
    );
    assert!(calls(&js.json("return quiet(20)")) > 1, "as in the makers' code");
}

/// The last slots are kept for a step's most, and a conversation holds no more tensors the longer it is.
#[test]
fn a_conversation_ends_with_its_slots_and_leaves_no_tensors() {
    let dir = tiny(&["hello", "world", "<|im_end|>"]);
    let js = converse(
        &dir,
        json!({"slots": 200, "max_tool_tokens": 20}),
        json!({"instructions": "A"}),
    );
    let held = js.json(
        "quiet(70); const a = ec.ml.memory().tensors; quiet(20); const b = ec.ml.memory().tensors
         const events = quiet(100); return [a, b, events, live.slots_used(), live.push(new Float32Array(5000))]",
    );
    assert_eq!(held[0], held[1], "tensors grow");
    assert_eq!(kinds(&held[2]), ["full"]);
    assert!(held[3].as_u64().expect("slots") <= 200);
    assert_eq!(held[4], json!([]));
    let left = js.json("live.finish(); return ec.ml.memory().tensors");
    assert!(left.as_u64() < held[1].as_u64(), "{left} of {}", held[1]);
}

/// A text longer than one pass is read whole, one with no room left for it ends the conversation, and instructions that
/// would leave no room are refused.
#[test]
fn a_long_text_is_read_in_pieces_and_only_where_there_is_room() {
    let dir = tiny(&["hello", "<|im_end|>"]);
    let js = converse(
        &dir,
        json!({"slots": 1500, "max_tool_tokens": 20}),
        json!({"instructions": "A"}),
    );
    let used = js.json(
        "const text = (n) => Array(n).fill('hello').join(' ')
         quiet(5); const before = live.slots_used(); live.tell('user', text(550)); quiet(4)
         const after = live.slots_used(); live.tell('user', text(1000)); return [after - before, quiet(5), live.slots_used()]",
    );
    assert!(used[0].as_u64().expect("slots") >= 550, "{used}");
    assert_eq!(kinds(&used[1]), ["full"]);
    assert!(used[2].as_u64().expect("slots") <= 1500, "{used}");
    let refused =
        js.json("live.finish(); try { reopen(Array(1450).fill('hello').join(' ')) } catch (e) { return e.message }");
    assert!(refused.as_str().is_some_and(|e| e.contains("1500 slots")), "{refused}");
}

/// The encoder's rows do not depend on how the sound is cut, and a stream does not touch another's state.
#[test]
fn the_encoder_gives_the_same_rows_however_the_sound_is_cut() {
    let dir = tiny(&["hello"]);
    let js = runtime(&dir.0, Device::Cpu);
    let v = js.json(
        "const load = () => ec.ml.load('encoder/model.safetensors', {only: 'encoder.'})
         const enc = ec.ml.require('lib/nemotron_encoder.js').load(load(), ec.ml.read_json('encoder/config.json'), {prime_frames: 4, lag_frames: 1})
         const pcm = ec.ml.randn(1280 * 70, {seed: 5}).mul(0.1).to_array()
         const cut = (size) => {
             const s = enc.open(), rows = []
             for (let i = 0; i < pcm.length; i += size) for (const r of s.push(pcm.slice(i, i + size))) rows.push(Array.from(r.to_array()))
             s.close()
             return rows
         }
         const whole = cut(pcm.length)
         const worst = [1280, 777].map((size) => {
             const other = cut(size)
             return other.length !== whole.length ? -1 : Math.max(...other.flatMap((r, i) => r.map((x, j) => Math.abs(x - whole[i][j]))))
         })
         return {rows: whole.length, worst}",
    );
    // a block late, and only whole pairs
    assert_eq!(v["rows"], 70);
    for worst in v["worst"].as_array().expect("two") {
        let worst = worst.as_f64().expect("a number");
        assert!((0.0..1e-4).contains(&worst), "{worst}");
    }
}

/// Slots run together give what they give one at a time: the windows keep what they look back to.
#[test]
fn the_fusion_gives_the_same_together_and_one_at_a_time() {
    let dir = tiny(&["hello"]);
    let js = runtime(&dir.0, Device::Cpu);
    let v = js.json(&format!(
        "const D = ec.ml.require('lib/duplex_heads.js')
         const w = Object.assign(Object.create(null), {{}})
         const sd = ec.ml.load('heads.safetensors'), t = {{}}
         for (const k of sd.keys()) t[k] = k === 'fusion.residual_scale' ? ec.ml.tensor(1) : sd.get(k)
         const heads = D.load(ec.ml.state_dict(t), ec.ml.load('audio_proj.safetensors'))
         const x = ec.ml.randn(300, {HIDDEN}, {{seed: 9}}), u = ec.ml.randn(300, {HIDDEN}, {{seed: 10}})
         return [false, true].map((closed) => {{
             const whole = heads.fuse(heads.state(), closed ? null : x, u, closed)
             const s = heads.state(), rows = []
             for (let i = 0; i < 300; i++) rows.push(heads.fuse(s, closed ? null : x.narrow(0, i, 1), u.narrow(0, i, 1), closed))
             return ec.ml.cat(rows, 0).sub(whole).abs().max().item()
         }})"
    ));
    for worst in v.as_array().expect("two") {
        assert!(worst.as_f64().expect("a number") < 1e-4, "{v}");
    }
}

// ---- the real model --------------------------------------------------------------------------------------------------

/// How far apart two tokens' logits are where another device's rounding may choose the other one.
const CLOSE: f64 = 0.5;

fn env_path(name: &str) -> PathBuf {
    PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set")))
}

/// Silero's detector on its real file: a voice in the recording is heard, and neither quiet nor loud noise is taken for one.
#[cfg(feature = "small-speech")]
#[test]
#[ignore = "the real AmphionLive files and a recording that begins with a voice"]
fn the_detector_tells_a_voice_from_noise() {
    let mut pcm = wav(&env_path("MOQUI_LIVE_WAV"));
    pcm.truncate(16000 * 3);
    let js = runtime(&env_path("MOQUI_LIVE_DIR"), Device::Cpu);
    let v = js.call_json(
        "pcm",
        "const vad = new ec.ml.VoiceDetector({file: 'silero_vad.onnx.gz'})
         const part = (sound) => {
             const one = vad.open(), heard = []
             for (let i = 0; i + 1280 <= sound.length; i += 1280) heard.push(one.push(sound.slice(i, i + 1280)) > 0.5)
             return heard.filter((voice) => voice).length / heard.length
         }
         let seed = 1
         const noise = pcm.map(() => { seed = (seed * 48271) % 2147483647; return seed / 2147483647 * 0.4 - 0.2 })
         return {voice: part(pcm), noise: part(noise), quiet: part(pcm.map(() => 0)), short: vad.open().push(pcm.slice(0, 100))}",
        &[&pcm],
    );
    println!("{v}");
    assert!(v["voice"].as_f64().expect("a part") > 0.7, "{v}");
    assert!(v["noise"].as_f64().expect("a part") < 0.1, "{v}");
    assert_eq!((&v["quiet"], &v["short"]), (&json!(0), &Value::Null), "{v}");
}

#[test]
#[ignore = "the real AmphionLive 4B, about 11 GB of files, against a reference made with the makers' code"]
fn follows_the_reference() {
    let dir = env_path("MOQUI_LIVE_DIR");
    let mut pcm = wav(&env_path("MOQUI_LIVE_WAV"));
    // a CPU is slower than the sound: its first seconds are enough there
    if let Some(seconds) = std::env::var("MOQUI_LIVE_SECONDS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
    {
        pcm.truncate(seconds * 16000);
    }
    let reference: Value =
        serde_json::from_slice(&std::fs::read(env_path("MOQUI_LIVE_REFERENCE")).expect("the reference")).expect("JSON");
    for device in common::real_devices() {
        // at f32 the language model alone is 16 GB
        if device.kind != DeviceKind::Cpu && device.strict {
            continue;
        }
        // the script's memory cap as the server sets it: the catalog's working_memory_mb and the engine's own 256
        let js = runtime_of(&dir, common::device(device.kind), 4096 + 256);
        let mut conf = json!({"trace": true, "unasked": true});
        if let (Some(to), Some(from)) = (conf.as_object_mut(), device.settings.as_object()) {
            to.extend(from.clone());
            // others to try, such as {"quantize_gpu": "q4_k"}
            if let Ok(more) = std::env::var("MOQUI_LIVE_CONF") {
                let more: Value = serde_json::from_str(&more).expect("MOQUI_LIVE_CONF");
                to.extend(more.as_object().expect("an object").clone());
            }
        }
        let started = Instant::now();
        js.json(&format!(
            "const script = ec.ml.require('amphionlive.js')
             globalThis.model = script.load({{dir: '.', files: {{'model.safetensors.index.json': 'model.safetensors.index.json'}}}}, {conf})
             globalThis.live = script.open(model, {{instructions: {}, tools: {}, silent: true}})
             return live.slots_used()",
            reference["instructions"], reference["tools"]
        ));
        println!("{}: loaded in {:.1} s", device.name, started.elapsed().as_secs_f64());
        let started = Instant::now();
        let mut events = Vec::new();
        let mut slowest = 0.0f64;
        for block in pcm.chunks(1280) {
            let at = Instant::now();
            let got = js.call_json("pcm", "return live.push(pcm)", &[block]);
            slowest = slowest.max(at.elapsed().as_secs_f64() * 1000.0);
            events.extend(got.as_array().expect("events").clone());
        }
        let blocks = pcm.len() / 1280;
        println!(
            "{}: {blocks} blocks of 80 ms, {:.1} ms each, the slowest {slowest:.0} ms",
            device.name,
            started.elapsed().as_secs_f64() * 1000.0 / blocks as f64
        );
        let steps: Vec<&Value> = events.iter().filter(|e| e["type"] == "trace").collect();
        let wanted = reference["steps"].as_array().expect("steps");
        let (mut worst, mut alike) = (0.0f64, 0);
        for (ours, theirs) in steps.iter().zip(wanted) {
            let off = (ours["p"].as_f64().expect("p") - theirs["p"].as_f64().expect("p")).abs();
            worst = worst.max(off);
            if ours["token"] != theirs["token"] {
                // the step before chose the word this one goes on from
                let gap = |at: usize| wanted[at]["gap"].as_f64().expect("gap");
                let close = gap(alike).min(gap(alike.saturating_sub(1)));
                println!(
                    "{}: step {alike} differs, where the choice was {close} apart",
                    device.name
                );
                assert!(
                    close < CLOSE,
                    "{}: step {alike} wrote {} for {}",
                    device.name,
                    ours["token"],
                    theirs["token"]
                );
                break;
            }
            alike += 1;
        }
        let due = wanted.len().min(pcm.len() / 1280);
        assert!(steps.len() + 2 >= due, "{} steps of {due}", steps.len());
        println!("{}: {alike} steps of {} alike", device.name, steps.len());
        let text: String = events
            .iter()
            .filter(|e| e["type"] != "trace")
            .map(|e| match e["type"].as_str() {
                Some("text") => e["delta"].as_str().unwrap_or("").to_string(),
                _ => format!("\n  {e} "),
            })
            .collect();
        println!("{}: the stop probability is within {worst:.4}{text}", device.name);
        let tolerance = if device.strict { 0.01 } else { 0.1 };
        assert!(
            worst < tolerance,
            "{}: the stop probability is {worst} off",
            device.name
        );
    }
}
