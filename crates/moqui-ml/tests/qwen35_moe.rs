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

//! Qwen3.5's MoE (`qwen35moe`) on Qwen4's engine against transformers (testdata/gen/qwen35_moe.py): a tiny one of made-up
//! weights, written as llama.cpp's converter writes them; and MiniCPM-o 5.5's language model (opt-in), also in a chat by
//! `ml/qwen4.js`.

use std::path::{Path, PathBuf};

use candle_core::quantized::gguf_file::Value as G;
use candle_core::quantized::{GgmlDType, QMatMul, QTensor};
use moqui_ml::ops::linear::Linear;
use moqui_ml::ops::qwen4::{Expert, Experts, Placement, Qwen4};
use moqui_ml::ops::SampleOptions;
use moqui_ml::tensor::Tensor;
use serde_json::Value;

#[allow(dead_code)]
#[path = "common/qwen4.rs"]
mod gguf;

fn reference(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/qwen35_moe")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn ids(reference: &Value) -> Vec<u32> {
    let ids = reference["ids"].as_array().unwrap();
    ids.iter().map(|id| id.as_u64().unwrap() as u32).collect()
}

fn rows(logits: &Tensor) -> Vec<Vec<f32>> {
    logits.to_vec2::<f32>().unwrap()
}

/// The logits after each of `ids`, run whole.
fn whole(model: &Qwen4, ids: &[u32]) -> Vec<Vec<f32>> {
    let mut state = model.state(ids.len()).unwrap();
    rows(&model.forward_checked(ids, &mut state).unwrap().1)
}

/// The tiny model's values from a tensor's name: testdata/gen/common.py's `weights`.
fn values(name: &str, count: usize) -> Vec<f32> {
    let hash = name
        .bytes()
        .fold(0x811c_9dc5u64, |h, b| ((h ^ u64::from(b)) * 0x0100_0193) & 0xffff_ffff);
    let seed = hash * 40503 + 12345;
    let value = |i: u64| {
        let mut x = (i * 2_654_435_761 + seed) & 0xffff_ffff;
        x ^= x >> 15;
        x = (x * 2_246_822_519) & 0xffff_ffff;
        x ^= x >> 13;
        let u = x as f64 / 4_294_967_296.0 - 0.5;
        (match name {
            _ if name.ends_with("norm.weight") => 1.0 + u * 0.5,
            _ if name.contains("embed_tokens") => u * 2.0,
            _ => u * 0.4,
        }) as f32
    };
    (0..count as u64).map(value).collect()
}

/// transformers' tensors of the tiny model as the GGUF has them.
struct Converter<'a> {
    tensors: &'a Value,
    k_heads: usize,
    v_heads: usize,
    out: Vec<(String, QTensor)>,
}

impl Converter<'_> {
    fn shape(&self, theirs: &str) -> Vec<usize> {
        let shape = self.tensors[theirs].as_array().unwrap_or_else(|| panic!("no {theirs}"));
        shape.iter().map(|n| n.as_u64().unwrap() as usize).collect()
    }

    fn put(&mut self, ours: String, values: Vec<f32>, shape: &[usize], dtype: GgmlDType) {
        let t = candle_core::Tensor::from_vec(values, shape, &candle_core::Device::Cpu).unwrap();
        self.out.push((ours, QTensor::quantize(&t, dtype).unwrap()));
    }

    fn as_is(&mut self, ours: &str, theirs: &str) {
        let shape = self.shape(theirs);
        let values = values(theirs, shape.iter().product());
        self.put(ours.to_string(), values, &shape, GgmlDType::F32);
    }

    /// A norm transformers holds less one.
    fn norm(&mut self, ours: &str, theirs: &str) {
        let shape = self.shape(theirs);
        let mut values = values(theirs, shape.iter().product());
        values.iter_mut().for_each(|v| *v += 1.0);
        self.put(ours.to_string(), values, &shape, GgmlDType::F32);
    }

    /// `rows` with the value heads from row `from` on in the file's order, head `h` beside key head `h % k_heads`.
    fn heads(&self, rows: Vec<Vec<f32>>, from: usize) -> Vec<Vec<f32>> {
        let each = (rows.len() - from) / self.v_heads;
        let of = |h: usize| (h % self.k_heads) * (self.v_heads / self.k_heads) + h / self.k_heads;
        let moved = (0..self.v_heads).flat_map(|h| (0..each).map(move |i| from + of(h) * each + i));
        (0..from).chain(moved).map(|row| rows[row].clone()).collect()
    }

    /// `theirs` by rows, its value heads from row `from` on moved, each value through `each`.
    fn by_head(&mut self, ours: &str, theirs: &str, from: usize, each: impl Fn(f32) -> f32) {
        let mut shape = self.shape(theirs);
        let all = values(theirs, shape.iter().product());
        let rows = all.chunks(all.len() / shape[0]).map(<[f32]>::to_vec).collect();
        let values = self.heads(rows, from).concat().into_iter().map(each).collect();
        if theirs.contains("conv1d") {
            shape.remove(1);
        }
        self.put(ours.to_string(), values, &shape, GgmlDType::F32);
    }
}

fn write_tiny(path: &Path, reference: &Value) {
    let c = &reference["config"];
    let n = |key: &str| c[key].as_u64().unwrap() as usize;
    let (k_heads, v_heads, state) = (
        n("linear_num_key_heads"),
        n("linear_num_value_heads"),
        n("linear_key_head_dim"),
    );
    let mut g = Converter {
        tensors: &reference["tensors"],
        k_heads,
        v_heads,
        out: Vec::new(),
    };
    g.as_is("token_embd.weight", "model.embed_tokens.weight");
    g.as_is("output.weight", "lm_head.weight");
    g.norm("output_norm.weight", "model.norm.weight");
    for (il, kind) in c["layer_types"].as_array().unwrap().iter().enumerate() {
        let ours = |name: &str| format!("blk.{il}.{name}");
        let theirs = |name: &str| format!("model.layers.{il}.{name}");
        g.norm(&ours("attn_norm.weight"), &theirs("input_layernorm.weight"));
        g.norm(
            &ours("post_attention_norm.weight"),
            &theirs("post_attention_layernorm.weight"),
        );
        if kind == "full_attention" {
            for (a, b) in [("q", "q_proj"), ("k", "k_proj"), ("v", "v_proj"), ("output", "o_proj")] {
                g.as_is(
                    &ours(&format!("attn_{a}.weight")),
                    &theirs(&format!("self_attn.{b}.weight")),
                );
            }
            for part in ["q", "k"] {
                g.norm(
                    &ours(&format!("attn_{part}_norm.weight")),
                    &theirs(&format!("self_attn.{part}_norm.weight")),
                );
            }
        } else {
            let keys = 2 * k_heads * state;
            for (a, b, from) in [
                ("attn_qkv.weight", "in_proj_qkv.weight", keys),
                ("ssm_conv1d.weight", "conv1d.weight", keys),
                ("attn_gate.weight", "in_proj_z.weight", 0),
                ("ssm_alpha.weight", "in_proj_a.weight", 0),
                ("ssm_beta.weight", "in_proj_b.weight", 0),
                ("ssm_dt.bias", "dt_bias", 0),
            ] {
                g.by_head(&ours(a), &theirs(&format!("linear_attn.{b}")), from, |v| v);
            }
            g.by_head(&ours("ssm_a"), &theirs("linear_attn.A_log"), 0, |v| -v.exp());
            g.as_is(&ours("ssm_norm.weight"), &theirs("linear_attn.norm.weight"));
            // the output's columns are the value heads
            let name = theirs("linear_attn.out_proj.weight");
            let [d, width] = g.shape(&name)[..] else {
                panic!("{name}")
            };
            let all = values(&name, d * width);
            let columns = (0..width)
                .map(|c| (0..d).map(|r| all[r * width + c]).collect())
                .collect();
            let columns: Vec<Vec<f32>> = g.heads(columns, 0);
            let values = (0..d * width).map(|i| columns[i % width][i / width]).collect();
            g.put(ours("ssm_out.weight"), values, &[d, width], GgmlDType::F32);
        }
        g.as_is(&ours("ffn_gate_inp.weight"), &theirs("mlp.gate.weight"));
        let name = theirs("mlp.shared_expert_gate.weight");
        let d = g.shape(&name)[1];
        g.put(
            ours("ffn_gate_inp_shexp.weight"),
            values(&name, d),
            &[d],
            GgmlDType::F32,
        );
        for part in ["gate", "up", "down"] {
            g.as_is(
                &ours(&format!("ffn_{part}_shexp.weight")),
                &theirs(&format!("mlp.shared_expert.{part}_proj.weight")),
            );
        }
        // the experts' gate and up projections are one tensor in transformers
        let name = theirs("mlp.experts.gate_up_proj");
        let [experts, both, d] = g.shape(&name)[..] else {
            panic!("{name}")
        };
        let (width, all) = (both / 2, values(&name, experts * both * d));
        for (at, part) in ["gate", "up"].into_iter().enumerate() {
            let of = |e: usize| all[(e * both + at * width) * d..][..width * d].to_vec();
            let values = (0..experts).flat_map(of).collect();
            g.put(
                ours(&format!("ffn_{part}_exps.weight")),
                values,
                &[experts, width, d],
                GgmlDType::Q8_0,
            );
        }
        let name = theirs("mlp.experts.down_proj");
        g.put(
            ours("ffn_down_exps.weight"),
            values(&name, experts * width * d),
            &[experts, d, width],
            GgmlDType::Q8_0,
        );
    }
    let mut meta = vec![("general.architecture".to_string(), G::String("qwen35moe".to_string()))];
    for (key, n) in [
        ("block_count", n("num_hidden_layers")),
        ("embedding_length", n("hidden_size")),
        ("full_attention_interval", 4),
        ("attention.head_count", n("num_attention_heads")),
        ("attention.head_count_kv", n("num_key_value_heads")),
        ("attention.key_length", n("head_dim")),
        ("ssm.group_count", k_heads),
        ("ssm.time_step_rank", v_heads),
        ("ssm.state_size", state),
        ("rope.dimension_count", n("head_dim") / 4),
        ("expert_used_count", n("num_experts_per_tok")),
    ] {
        meta.push((format!("qwen35moe.{key}"), G::U32(n as u32)));
    }
    meta.push(("qwen35moe.rope.freq_base".into(), G::F32(10_000.0)));
    meta.push(("qwen35moe.attention.layer_norm_rms_epsilon".into(), G::F32(1e-6)));
    let sections = [2, 1, 1, 0].map(G::U32).to_vec();
    meta.push(("qwen35moe.rope.dimension_sections".into(), G::Array(sections)));
    gguf::write(path, &meta, &g.out);
}

/// The experts' products at f32, of the weights the file has.
fn exact_experts(model: &mut Qwen4) {
    for layer in &mut model.layers {
        let Experts::Stacked { gate, up, down, .. } = &layer.moe.experts else {
            panic!("not stacked");
        };
        let [gate, up, down] = [gate, up, down].map(|m| match m {
            QMatMul::QTensor(q) => q.dequantize(&candle_core::Device::Cpu).unwrap(),
            _ => panic!("not quantized"),
        });
        let of = |t: &candle_core::Tensor, e: usize| {
            Linear::dense(
                Tensor::from_candle(t.get(e).unwrap().contiguous().unwrap()).unwrap(),
                None,
            )
        };
        let expert = |e: usize| Expert {
            gate: of(&gate, e),
            up: of(&up, e),
            down: of(&down, e),
        };
        layer.moe.experts = Experts::Split((0..gate.dim(0).unwrap()).map(expert).collect());
    }
}

/// The same logits as transformers', the tokens run whole, one at a time, in two pieces beside another sequence, and
/// again after a step back.
#[test]
fn a_tiny_one_gives_transformers_logits() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("qwen35-moe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("tiny.gguf");
    let reference = reference("tiny.json");
    write_tiny(&file, &reference);
    let placement = Placement {
        // as `ml/qwen4.js` asks: a model with no drafting block has none
        mtp: true,
        ..Placement::cpu()
    };
    let mut model = Qwen4::load_on(&file, None, &placement).unwrap();
    assert!(model.mtp.is_none() && model.engram.is_none());
    let ids = ids(&reference);
    let want: Vec<Vec<f32>> = serde_json::from_value(reference["logits"].clone()).unwrap();
    let near = |how: &str, got: &[Vec<f32>], want: &[Vec<f32>], off: f32| {
        assert_eq!(got.len(), want.len(), "{how}");
        for (at, (got, want)) in got.iter().zip(want).enumerate() {
            let most = got.iter().zip(want).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(most < off, "{how}: token {at} is {most} off");
        }
    };
    // the CPU's products with 8 bit weights round what goes into them too, which here can choose another expert
    exact_experts(&mut model);
    near("whole", &whole(&model, &ids), &want, 2e-4);

    let mut state = model.state(32).unwrap();
    let single: Vec<Vec<f32>> = ids
        .iter()
        .map(|&id| model.forward(&[id], &mut state).unwrap())
        .collect();
    near("one at a time", &single, &want, 2e-4);

    let mut state = model.state(32).unwrap();
    model.forward(&ids[..5], &mut state).unwrap();
    model.forward_checked(&[ids[5], 1, 2], &mut state).unwrap();
    model.rollback(&mut state, 1).unwrap();
    near(
        "after a step back",
        &[model.forward(&ids[6..], &mut state).unwrap()],
        &want[ids.len() - 1..],
        2e-4,
    );

    let greedy = SampleOptions {
        temperature: 0.0,
        ..SampleOptions::default()
    };
    let mut alone = model.context(64, 0).unwrap();
    alone.prefill(&model, &ids).unwrap();
    let alone: Vec<u32> = (0..8).flat_map(|_| alone.step(&model, &greedy, 3).unwrap()).collect();
    let (mut a, mut b) = (model.context(64, 0).unwrap(), model.context(64, 0).unwrap());
    a.prefill(&model, &ids).unwrap();
    b.prefill(&model, &ids[3..]).unwrap();
    let mut together = Vec::new();
    for _ in 0..8 {
        let mut out =
            moqui_ml::ops::qwen4::Context::step_many(&model, &mut [(&mut a, &greedy, 0), (&mut b, &greedy, 0)])
                .unwrap();
        together.append(&mut out[0]);
    }
    assert_eq!(together, alone, "beside another sequence");

    let wrong = gguf::FILES[0];
    gguf::write_body(&dir, true);
    let error = Qwen4::load_on(&dir.join(wrong), None, &placement).err().unwrap();
    assert!(error.to_string().contains("engram"), "{error}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// MiniCPM-o 5.5's language model, its GGUF named by `MOQUI_QWEN35_MOE`, on `MOQUI_ML_TEST_DEVICE` (the CPU with none)
/// and `MOQUI_QWEN4_SECOND_DEVICE`: the tokenizer's ids, the logits
/// beside transformers' for the same weights, and the time a token takes.
#[test]
#[ignore = "needs MiniCPM-o 5.5's GGUF, 21 GB"]
fn minicpm_o_gives_transformers_logits() {
    let file = PathBuf::from(std::env::var_os("MOQUI_QWEN35_MOE").expect("MOQUI_QWEN35_MOE"));
    let reference = reference("real.json");
    let config = moqui_ml::ops::qwen4::PlacementConfig {
        device: std::env::var("MOQUI_ML_TEST_DEVICE").unwrap_or_else(|_| "cpu".to_string()),
        second_device: std::env::var("MOQUI_QWEN4_SECOND_DEVICE").ok(),
        contexts: Some(1),
        reserve_others: 0,
        ..Default::default()
    };
    let began = std::time::Instant::now();
    let (model, plan) = Qwen4::load_with(&file, None, &config, true).unwrap();
    println!("loaded in {:.1} s: {}", began.elapsed().as_secs_f64(), plan.describe());

    let mut from = std::fs::File::open(&file).unwrap();
    let content = candle_core::quantized::gguf_file::Content::read(&mut from).unwrap();
    let tokenizer = moqui_ml::tokenizer::Tokenizer::from_gguf(&content.metadata.into_iter().collect()).unwrap();
    let ids = ids(&reference);
    let text = reference["text"].as_str().unwrap();
    assert_eq!(tokenizer.encode(text, false).unwrap(), ids);

    // a token at a time: what a step back needs is kept for each token of a call that gives all their logits
    let mut state = model.state(ids.len()).unwrap();
    let got: Vec<Vec<f32>> = ids
        .iter()
        .map(|&id| model.forward(&[id], &mut state).unwrap())
        .collect();
    let at_once = model.forward(&ids, &mut model.state(ids.len()).unwrap()).unwrap();
    let off = at_once.iter().zip(&got[ids.len() - 1]).map(|(a, b)| (a - b).abs());
    println!(
        "the last token's, run whole: {:.3} off at most",
        off.fold(0.0, f32::max)
    );
    let (mut sum, mut count, mut most, mut same) = (0.0, 0, 0f32, 0);
    let mut loss = 0.0;
    for (at, (got, top)) in got.iter().zip(reference["top"].as_array().unwrap()).enumerate() {
        let best = (0..got.len()).max_by(|&a, &b| got[a].total_cmp(&got[b])).unwrap();
        same += usize::from(top[0][0] == best);
        for pair in top.as_array().unwrap() {
            let off = (got[pair[0].as_u64().unwrap() as usize] - pair[1].as_f64().unwrap() as f32).abs();
            (sum, count, most) = (sum + off as f64, count + 1, most.max(off));
        }
        if let Some(&next) = ids.get(at + 1) {
            let total: f64 = got.iter().map(|&v| (v as f64).exp()).sum();
            loss -= ((got[next as usize] as f64).exp() / total).ln();
        }
    }
    let loss = loss / (ids.len() - 1) as f64;
    let mean = sum / f64::from(count);
    println!(
        "{mean:.4} off on average, {most:.3} at most; the same first choice {same} of {}; loss {loss:.4}",
        ids.len()
    );

    let mut state = model.state(2048).unwrap();
    let prompt: Vec<u32> = ids.iter().copied().cycle().take(1024).collect();
    let began = std::time::Instant::now();
    model.forward(&prompt, &mut state).unwrap();
    println!("a prompt of 1024 in {:.2} s", began.elapsed().as_secs_f64());
    let began = std::time::Instant::now();
    for &id in &ids {
        model.forward(&[id], &mut state).unwrap();
    }
    println!(
        "{:.1} ms a token",
        began.elapsed().as_secs_f64() * 1000.0 / ids.len() as f64
    );
    // Vulkan's products are at f32 (0.02); the CPU's and CUDA's round what goes into them to 8 bits, as llama.cpp's do
    let (most, least) = if config.device.starts_with("vulkan") {
        (0.05, 97)
    } else {
        (0.2, 90)
    };
    assert!(
        mean < most && same * 100 >= ids.len() * least,
        "too far from transformers"
    );
    assert!((loss - reference["loss"].as_f64().unwrap()).abs() < 0.03, "loss {loss}");
}

/// The same model by `ml/qwen4.js`, as a chat model: an answer, one that goes on from it, and a tool call.
#[test]
#[ignore = "needs MiniCPM-o 5.5's GGUF, 21 GB, and a GPU"]
fn minicpm_o_chats_by_the_script() {
    use moqui_ml::session::{Engine, EngineConfig, EngineHooks, Mode, ModelSpec, Request, Response};
    use serde_json::json;

    let file = PathBuf::from(std::env::var_os("MOQUI_QWEN35_MOE").expect("MOQUI_QWEN35_MOE"));
    let scripts = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml");
    let device = std::env::var("MOQUI_ML_TEST_DEVICE").expect("MOQUI_ML_TEST_DEVICE");
    let spec = ModelSpec {
        id: "minicpm-o".to_string(),
        mode: Mode::Chat,
        script: scripts.join("qwen4.js"),
        script_sha256: None,
        settings: json!({"places_itself": true, "max_tokens": 16384, "contexts": 1}),
        dir: file.parent().unwrap().to_path_buf(),
        files: vec![file.file_name().unwrap().to_string_lossy().into_owned()],
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: moqui_ml::store::need::Need {
            weights_bytes: std::fs::metadata(&file).unwrap().len(),
            working_bytes: 8 << 30,
            exact: true,
        },
        dtype: None,
        device: None,
        lib_roots: vec![scripts],
    };
    let config = EngineConfig {
        max_concurrent: 1,
        device: moqui_ml::device::DeviceKind::parse(&device).unwrap(),
        ..EngineConfig::default()
    };
    let engine = Engine::new(config, EngineHooks::default());
    let session = engine.open(&spec, "test", json!({})).expect("opens");
    let ask = |messages: Value, options: Value| -> Value {
        let request = Request::Generate {
            messages,
            options,
            images: Vec::new(),
        };
        match session.call(request) {
            Ok(Response::Generated { result, .. }) => result,
            other => panic!("{other:?}"),
        }
    };
    let options = json!({"temperature": 0, "max_tokens": 200, "cache": "talk", "enable_thinking": false});
    let mut talk =
        vec![json!({"role": "user", "content": "What is the capital of Peru? Answer in one short sentence."})];
    let first = ask(json!(talk), options.clone());
    println!("{first}");
    assert!(first["text"].as_str().unwrap().contains("Lima"), "{first}");
    talk.push(json!({"role": "assistant", "content": first["text"]}));
    talk.push(json!({"role": "user", "content": "And which ocean is it on?"}));
    let second = ask(json!(talk), options.clone());
    println!("{second}");
    assert!(second["text"].as_str().unwrap().contains("Pacific"), "{second}");
    let mut with_tool = options;
    with_tool["tools"] = json!([{"type": "function", "function": {"name": "find_orders",
        "description": "Finds the orders of a customer", "parameters": {"type": "object",
        "properties": {"customer": {"type": "string"}}, "required": ["customer"]}}}]);
    let call = ask(
        json!([{"role": "user", "content": "Which orders does Bob Acme have?"}]),
        with_tool,
    );
    println!("{call}");
    // as it wrote it: the server's facade reads it (`tool_format`)
    let text = call["text"].as_str().unwrap();
    assert!(
        text.starts_with("<tool_call>\n<function=find_orders>") && text.contains("Bob Acme"),
        "{call}"
    );
}
