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

//! Qwen4's checks on the real files (plans/archive/Qwen4-Local.md), opt-in since the files are 36 GB:
//! `MOQUI_QWEN4_GGUF=<dir> cargo test -p moqui-ml --release --test qwen4 -- --ignored --nocapture`, with `<dir>` holding
//! Unsloth's `Qwen4-35B-A3B-UD-*-0000{1,2}-of-00002.gguf` (the second shard is the engram).

use std::path::PathBuf;

use candle_core::quantized::gguf_file::Content;
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
use moqui_ml::ops::qwen4::Placement;
use moqui_ml::ops::qwen4::{EngramTable, NgramHash, NgramHistory, Qwen4};
use moqui_ml::tensor::Device;

fn dir() -> PathBuf {
    PathBuf::from(std::env::var("MOQUI_QWEN4_GGUF").unwrap_or("/mnt/bigdisk/models/unsloth/Qwen4-35B-A3B-GGUF".into()))
}

/// The quantization the tests run: `MOQUI_QWEN4_QUANT`, else UD-Q4_K_XL, and in a Metal build UD-IQ4_NL (the one a Mac
/// of 32 GB has room for, plans/archive/Qwen4-Metal.md).
fn quant() -> String {
    std::env::var("MOQUI_QWEN4_QUANT").unwrap_or_else(|_| {
        let metal = cfg!(feature = "metal");
        if metal { "UD-IQ4_NL" } else { "UD-Q4_K_XL" }.to_string()
    })
}

/// A shard of `quant`'s file, in the directory itself or, as the publisher and our store have them, in one by its name;
/// ISTA-DASLab's GSQ-RCO files share one engram, at Q8_0 here, in `ngram`.
fn shard(quant: &str, n: u32) -> PathBuf {
    if n == 2 && quant.starts_with("GSQ-RCO") {
        return dir().join("ngram/Qwen4-35B-A3B-ngram-Q8_0.gguf");
    }
    let name = format!("Qwen4-35B-A3B-{quant}-0000{n}-of-00002.gguf");
    let by_quant = dir().join(quant).join(&name);
    if by_quant.is_file() {
        by_quant
    } else {
        dir().join(name)
    }
}

/// The body and the engram of [`quant`].
fn body() -> PathBuf {
    shard(&quant(), 1)
}

fn engram() -> PathBuf {
    shard(&quant(), 2)
}

/// A figure of this process's `/proc/self/status` in GiB (`VmRSS:`, `RssAnon:`, `RssFile:`): mapped CPU experts are
/// file pages, copied ones anonymous memory.
#[allow(dead_code)]
fn status_gib(key: &str) -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1).and_then(|kb| kb.parse::<f64>().ok()))
        })
        .map_or(0.0, |kb| kb / (1u64 << 20) as f64)
}

#[allow(dead_code)]
fn rss() -> String {
    format!(
        "RSS {:.2} GiB (anonymous {:.2}, file {:.2})",
        status_gib("VmRSS:"),
        status_gib("RssAnon:"),
        status_gib("RssFile:")
    )
}

#[allow(dead_code)]
fn env(k: &str, d: usize) -> usize {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

/// The GPU's name: `MOQUI_QWEN4_DEVICE`, else `cuda:N` (`MOQUI_QWEN4_CUDA`, 0) in a CUDA build, `metal` in a Metal
/// one and `vulkan:0` in a Vulkan one.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
fn gpu_name() -> String {
    std::env::var("MOQUI_QWEN4_DEVICE").unwrap_or_else(|_| {
        if cfg!(feature = "cuda") {
            format!("cuda:{}", env("MOQUI_QWEN4_CUDA", 0))
        } else if cfg!(feature = "metal") {
            "metal".to_string()
        } else {
            "vulkan:0".to_string()
        }
    })
}

/// Whether the tests run on a Vulkan GPU.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
fn on_vulkan() -> bool {
    gpu_name().starts_with("vulkan")
}

#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
fn gpu_kind() -> moqui_ml::device::DeviceKind {
    moqui_ml::device::DeviceKind::parse(&gpu_name()).unwrap()
}

#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
fn gpu() -> Device {
    moqui_ml::device::device(gpu_kind()).unwrap()
}

/// A GPU's free memory in GiB.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
fn free_gib(device: &Device) -> f64 {
    device.synchronize().unwrap();
    moqui_ml::device::gpu_memory(device)
        .and_then(|m| m.available_bytes)
        .map_or(0.0, |b| b as f64 / (1u64 << 30) as f64)
}

/// The model on [`gpu`] (the routed experts of the first `cpu_layers` layers on the CPU), with the cache
/// (`MOQUI_QWEN4_KV`), the split (`MOQUI_QWEN4_SPLIT`) and QSA (`MOQUI_QWEN4_DENSE` for none) the environment says.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
fn placed(cpu_layers: usize, mtp: bool) -> Placement {
    Placement {
        device: gpu(),
        cpu_expert_layers: env("MOQUI_QWEN4_CPU_EXPERT_LAYERS", cpu_layers),
        engram_cache: env("MOQUI_QWEN4_ENGRAM_CACHE_MB", 0) << 20,
        decode_threads: env(
            "MOQUI_QWEN4_DECODE_THREADS",
            moqui_ml::ops::qwen4::model::default_decode_threads(),
        ),
        split: split_from_env(),
        mtp: mtp || std::env::var_os("MOQUI_QWEN4_MTP").is_some(),
        kv_cache: kv_cache_from_env(),
        qsa: std::env::var_os("MOQUI_QWEN4_DENSE").is_none(),
        map_weights: true,
    }
}

/// The layers whose experts stay on the CPU beside one discrete GPU of 16 GB (CUDA's or Vulkan's); Metal holds the
/// model whole.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
const ONE_GPU_CPU_LAYERS: usize = if cfg!(any(feature = "cuda", feature = "vulkan")) {
    18
} else {
    0
};

/// llama.cpp's reference for a long prompt (`testdata/qwen4/long_{tokens}.json`), what it gave on [`quant`]'s file:
/// another quantization's answers are in a file of their own, over the same prompt.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
fn long_reference(tokens: usize) -> serde_json::Value {
    let read = |name: String| -> serde_json::Value {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/qwen4")
            .join(name);
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
            .unwrap()
    };
    let mut reference = read(format!("long_{tokens}.json"));
    if quant() != "UD-Q4_K_XL" {
        let theirs = read(format!("long_{tokens}_{}.json", quant().to_lowercase()));
        for k in ["top", "generated", "steps"] {
            reference[k] = theirs[k].clone();
        }
    }
    reference
}

/// A model's settings with the engram named as its catalog entry names it (`engram`), where its file is not the second
/// shard by name (GSQ-RCO's, in `ngram`), as `ml/qwen4.js` finds it.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
fn with_engram(mut settings: serde_json::Value, files: &[String]) -> serde_json::Value {
    if !files[1].ends_with("-00002-of-00002.gguf") {
        settings["engram"] = serde_json::Value::String(files[1].clone());
    }
    settings
}

/// The directory of the two shards and their paths in it (GSQ-RCO's engram is in `ngram`), for a
/// [`ModelSpec`](moqui_ml::session::ModelSpec).
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
fn model_files() -> (PathBuf, Vec<String>) {
    let shards = [body(), engram()];
    let dir = shards[0].parent().unwrap().to_path_buf();
    let names = shards
        .iter()
        .map(|s| s.strip_prefix(&dir).unwrap().to_string_lossy().into_owned())
        .collect();
    (dir, names)
}

#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
fn prompt_of(reference: &serde_json::Value) -> Vec<u32> {
    reference["prompt"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap() as u32)
        .collect()
}

/// The hash's constants from the body's metadata.
fn hash(content: &Content) -> NgramHash {
    let get = |k: &str| {
        content
            .metadata
            .get(&format!("qwen4exp.ple.{k}"))
            .unwrap_or_else(|| panic!("no {k}"))
    };
    let u64s = |k: &str| -> Vec<u64> {
        get(k)
            .to_vec()
            .unwrap()
            .iter()
            .map(|v| v.to_u64().or_else(|_| v.to_u32().map(u64::from)).unwrap())
            .collect()
    };
    NgramHash {
        ngram_size: get("ngram_size").to_u32().unwrap() as usize,
        heads_per_ngram: get("heads_per_ngram").to_u32().unwrap() as usize,
        multipliers: u64s("layer_multipliers"),
        head_offsets: u64s("head_offsets"),
        head_sizes: u64s("head_vocab_sizes"),
        eos: get("eos_token_id").to_u32().unwrap(),
    }
}

/// The bodies read (the IQ4_NL one has IQ4_XS experts), and the engram's rows for a few tokens are finite and differ
/// by token; prints rows for a cross-check against gguf-py's dequantization.
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB)"]
fn reads_the_files_and_the_engram() {
    let mut hashes = Vec::new();
    // quant()'s, and Unsloth's two where the directory has them
    let mut quants = vec![quant()];
    quants.extend(
        ["UD-Q4_K_XL", "UD-IQ4_NL"]
            .map(String::from)
            .into_iter()
            .filter(|q| *q != quant() && shard(q, 1).is_file()),
    );
    for quant in quants {
        let path = shard(&quant, 1);
        let content = Content::read(&mut std::fs::File::open(&path).unwrap()).unwrap();
        let mut types = std::collections::BTreeMap::new();
        for info in content.tensor_infos.values() {
            *types.entry(format!("{:?}", info.ggml_dtype)).or_insert(0) += 1;
        }
        println!("{quant}: {} tensors {types:?}", content.tensor_infos.len());
        // the store's lean reader of the tensor table (what admission counts mapped) agrees with candle's sizes
        use candle_core::quantized::GgmlDType;
        let quantized: u64 = content
            .tensor_infos
            .values()
            .filter(|i| !matches!(i.ggml_dtype, GgmlDType::F32 | GgmlDType::F16 | GgmlDType::BF16))
            .map(|i| (i.shape.elem_count() / i.ggml_dtype.block_size() * i.ggml_dtype.type_size()) as u64)
            .sum();
        assert_eq!(
            moqui_ml::store::gguf::quantized_bytes(&path),
            Some(quantized),
            "{quant}"
        );
        hashes.push(hash(&content));
    }
    assert!(hashes.windows(2).all(|h| h[0] == h[1]));
    let hash = &hashes[0];
    hash.validate().unwrap();

    let table = EngramTable::open(&engram()).unwrap();
    println!(
        "engram: {} rows of {} at {:?}",
        table.rows(),
        table.row_elems(),
        table.dtype()
    );
    let tokens = [9707u32, 11, 1879];
    let ids = NgramHistory::new().rows(hash, &tokens);
    let rows = table.gather(&ids, &Device::Cpu).unwrap().to_vec2::<f32>().unwrap();
    assert_eq!(rows.len(), tokens.len() * hash.heads());
    assert!(rows.iter().flatten().all(|v| v.is_finite()));
    assert_ne!(rows[0], rows[16]);
    for (id, row) in ids.iter().zip(&rows).take(3) {
        println!("row {id}: {:?}", &row[..6]);
    }
}

/// One prompt's reference from llama.cpp.
struct Reference {
    name: &'static str,
    prompt: &'static [u32],
    /// The greedy tokens it generated.
    generated: &'static [u32],
    /// Its top 5 (token, log probability) at the first step.
    top: [(u32, f32); 5],
    /// Steps where llama.cpp's own CPU and GPU runs chose differently: near ties that rounding decides, reported but
    /// not checked.
    ties: &'static [usize],
}

/// llama.cpp's greedy continuations of two prompts on the same file, on its CPU (llama-server at e43fe3b, `-ngl 0`):
/// the prompt's tokens, the 12 tokens it generated, and its top 5 (token, log probability) at the first step.
const UD_Q4_K_XL: [Reference; 2] = [
    Reference {
        name: "The capital of France is",
        prompt: &[760, 6511, 314, 9338, 369],
        generated: &[11751, 13, 561, 6511, 314, 9338, 369, 524, 6924, 13, 14833, 11],
        top: [
            (11751, -0.9903),
            (3750, -2.4957),
            (31586, -2.7462),
            (1259, -2.8315),
            (7172, -3.1819),
        ],
        // "France" (9338) on its CPU, "Germany" (9564) on its GPUs.
        ties: &[5],
    },
    Reference {
        name: "def fibonacci(n): ...",
        prompt: &[
            727, 73111, 1393, 1590, 198, 262, 4071, 5423, 279, 307, 7324, 76938, 1324, 71483, 198,
        ],
        generated: &[262, 413, 307, 2564, 220, 16, 25, 198, 285, 460, 307, 198],
        top: [
            (262, -0.005),
            (1031, -5.5148),
            (695, -8.5706),
            (5690, -9.0427),
            (256, -9.1192),
        ],
        ties: &[],
    },
];

/// The same on UD-IQ4_NL, on llama.cpp's Metal (an M1 Pro, f16 cache; `testdata/gen/qwen4_llama.py`).
const UD_IQ4_NL: [Reference; 2] = [
    Reference {
        name: "The capital of France is",
        prompt: &[760, 6511, 314, 9338, 369],
        generated: &[11751, 13, 561, 6511, 314, 9564, 369, 19241, 13, 561, 6511, 314],
        top: [
            (11751, -1.3241),
            (31586, -2.4083),
            (3750, -2.4614),
            (1259, -2.6577),
            (7201, -3.0649),
        ],
        // Its first two 0.045 apart.
        ties: &[5],
    },
    Reference {
        name: "def fibonacci(n): ...",
        prompt: &[
            727, 73111, 1393, 1590, 198, 262, 4071, 5423, 279, 307, 7324, 76938, 1324, 71483, 198,
        ],
        generated: &[262, 413, 307, 2564, 220, 16, 25, 198, 285, 460, 307, 198],
        top: [
            (262, -0.005),
            (1031, -5.4872),
            (695, -8.9055),
            (2, -9.1893),
            (5690, -9.1894),
        ],
        ties: &[],
    },
];

/// The same on UD-Q3_K_XL, on the same Metal and llama.cpp.
const UD_Q3_K_XL: [Reference; 2] = [
    Reference {
        name: "The capital of France is",
        prompt: &[760, 6511, 314, 9338, 369],
        generated: &[11751, 13, 561, 6511, 314, 9338, 369, 524, 53347, 13, 14833, 11],
        top: [
            (11751, -1.2826),
            (1259, -2.2183),
            (3750, -2.5307),
            (31586, -2.891),
            (7172, -3.0844),
        ],
        ties: &[],
    },
    Reference {
        name: "def fibonacci(n): ...",
        prompt: &[
            727, 73111, 1393, 1590, 198, 262, 4071, 5423, 279, 307, 7324, 76938, 1324, 71483, 198,
        ],
        generated: &[262, 413, 307, 2564, 220, 16, 25, 198, 285, 460, 307, 198],
        top: [
            (262, -0.0067),
            (1031, -5.1844),
            (695, -8.4373),
            (5690, -8.5408),
            (256, -9.0857),
        ],
        ties: &[],
    },
];

/// The same on ISTA-DASLab's GSQ-RCO IQ3_S with its Q8_0 engram, on the same Metal and llama.cpp.
const GSQ_RCO_IQ3_S: [Reference; 2] = [
    Reference {
        name: "The capital of France is",
        prompt: &[760, 6511, 314, 9338, 369],
        generated: &[11751, 13, 561, 6511, 314, 17163, 369, 23327, 13, 561, 6511, 314],
        top: [
            (11751, -1.4643),
            (31586, -2.1837),
            (3750, -2.3984),
            (1259, -2.692),
            (264, -3.0808),
        ],
        // Its first two 0.129 apart.
        ties: &[5],
    },
    Reference {
        name: "def fibonacci(n): ...",
        prompt: &[
            727, 73111, 1393, 1590, 198, 262, 4071, 5423, 279, 307, 7324, 76938, 1324, 71483, 198,
        ],
        generated: &[262, 413, 307, 2564, 220, 15, 25, 198, 285, 460, 220, 15],
        top: [
            (262, -0.0039),
            (1031, -5.844),
            (695, -8.5702),
            (256, -8.899),
            (5690, -8.9986),
        ],
        ties: &[],
    },
];

/// The references of [`quant`]'s file: each quantization's weights are their own model, whose near ties go their own way.
fn references() -> &'static [Reference; 2] {
    match quant().as_str() {
        "UD-Q4_K_XL" => &UD_Q4_K_XL,
        "UD-IQ4_NL" => &UD_IQ4_NL,
        "UD-Q3_K_XL" => &UD_Q3_K_XL,
        "GSQ-RCO-IQ3_S" => &GSQ_RCO_IQ3_S,
        other => panic!("no llama.cpp reference for {other}"),
    }
}

/// How far below our best token llama.cpp's choice may be on most steps, in log probability.
const TIE: f32 = 0.15;

/// How far below it llama.cpp's choice may be on any step that is not a known tie. The decode is sensitive to rounding:
/// the same tokens fed whole or one at a time move the logits by up to 1.7 here (a 0.001 difference in a router's
/// rows, from a 9-row against a 1-row matmul, grows through the hyper-connection gates), so near ties go either way;
/// a real fault (a position, a head, a scale) puts llama.cpp's tokens several nats down within a few steps.
const FAR: f32 = 1.0;

/// Feeds llama.cpp's tokens after the prompt and checks at each step how far below our best its next token is: at most
/// [`FAR`] (but at its known ties), and at most `tie` on at least 80% of the steps.
fn agrees(model: &Qwen4, r: &Reference, tie: f32) -> Vec<f32> {
    let mut state = model.state(4096).unwrap();
    let mut lp = log_softmax(&model.forward(r.prompt, &mut state).unwrap());
    let first = lp.clone();
    let mut close = 0;
    for (step, &next) in r.generated.iter().enumerate() {
        let best = lp.iter().cloned().fold(f32::MIN, f32::max);
        let gap = best - lp[next as usize];
        if gap > 0.0 {
            println!("  {} step {step}: llama's {next} is {gap:.3} below our best", r.name);
        }
        assert!(
            gap <= FAR || r.ties.contains(&step),
            "{}, step {step}: llama.cpp's token {next} is {gap} below our best",
            r.name
        );
        close += usize::from(gap <= tie);
        lp = log_softmax(&model.forward(&[next], &mut state).unwrap());
    }
    assert!(
        close * 5 >= r.generated.len() * 4,
        "{}: only {close} of {} steps within {tie}",
        r.name,
        r.generated.len()
    );
    first
}

fn log_softmax(logits: &[f32]) -> Vec<f32> {
    let max = logits.iter().cloned().fold(f32::MIN, f32::max);
    let sum: f32 = logits.iter().map(|l| (l - max).exp()).sum();
    logits.iter().map(|l| l - max - sum.ln()).collect()
}

/// The whole model on the CPU agrees with llama.cpp on the same file ([`agrees`]), and its first step's top 5 log
/// probabilities are near llama.cpp's.
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB) and about 35 GB of memory"]
fn agrees_with_llama_cpp() {
    let started = std::time::Instant::now();
    let model = Qwen4::load(&body(), Some(&engram())).unwrap();
    println!("loaded in {:.1}s", started.elapsed().as_secs_f32());
    let mut worst = 0f32;
    for r in references() {
        let started = std::time::Instant::now();
        let lp = agrees(&model, r, TIE);
        let per = started.elapsed().as_secs_f32() / (r.prompt.len() + r.generated.len()) as f32;
        let mut order: Vec<u32> = (0..lp.len() as u32).collect();
        order.sort_by(|&a, &b| lp[b as usize].total_cmp(&lp[a as usize]));
        let top: Vec<(u32, f32)> = order[..5].iter().map(|&t| (t, lp[t as usize])).collect();
        println!("{}: {per:.3} s/token\n  top 5  {top:?}\n  llama  {:?}", r.name, r.top);
        for (t, lw) in r.top {
            worst = worst.max((lp[t as usize] - lw).abs());
        }
    }
    println!("largest top-5 log probability difference at the first step: {worst:.3}");
    // Bound by the noise of our own CPU path: the same prompt fed whole or a token at a time (the same arithmetic in
    // other orders) moves these values by up to 0.67, as a near tie between a router's 8th and 9th experts goes either
    // way and the layers after grow the difference. llama.cpp's own CPU and GPU runs differ by up to 0.11 here.
    assert!(
        worst < 0.8,
        "first-step log probabilities differ from llama.cpp's by {worst}"
    );
}

/// Sums of the intermediate tensors for the first prompt, beside llama-eval-callback's (CPU) when its dump is given:
/// `MOQUI_QWEN4_EVALCB=<dump> cargo test -p moqui-ml --release --test qwen4 trace -- --ignored --nocapture`.
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB) and about 35 GB of memory"]
fn trace_against_llama_cpp() {
    let mut theirs = std::collections::HashMap::new();
    if let Ok(dump) = std::env::var("MOQUI_QWEN4_EVALCB") {
        let text = std::fs::read_to_string(dump).unwrap();
        let mut name: Option<String> = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("common_debug_cb_eval:") {
                name = rest.split(" = ").next().map(|n| n.trim().to_string());
            } else if let Some(sum) = line.trim().strip_prefix("sum = ") {
                if let Some(n) = name.take() {
                    theirs.entry(n).or_insert(sum.parse::<f64>().unwrap());
                }
            }
        }
    }
    let model = Qwen4::load(&body(), Some(&engram())).unwrap();
    let mut state = model.state(64).unwrap();
    let mut trace = |name: &str, t: &moqui_ml::tensor::Tensor| {
        let sum = t
            .flatten_all()
            .unwrap()
            .to_vec1::<f32>()
            .unwrap()
            .iter()
            .map(|&v| v as f64)
            .sum::<f64>();
        match theirs.get(name) {
            Some(&want) => println!(
                "{name:>22} {sum:>14.6} {want:>14.6} {:>10.2e}",
                (sum - want) / want.abs().max(1.0)
            ),
            None => println!("{name:>22} {sum:>14.6}"),
        }
    };
    model
        .forward_traced(references()[0].prompt, &mut state, &mut trace)
        .unwrap();
}

/// The model on a GPU, the routed experts of the first `MOQUI_QWEN4_CPU_EXPERT_LAYERS` layers (18 in a CUDA or Vulkan
/// build, none in a Metal one) on the CPU: agrees with llama.cpp as on the CPU, and times a prompt and 64 greedy tokens
/// (on Vulkan, with the ops that ran on the CPU through a round trip). GPU `MOQUI_QWEN4_DEVICE` (`vulkan:N` for
/// Vulkan's), else `MOQUI_QWEN4_CUDA` (default 0, in PCI bus order when `CUDA_DEVICE_ORDER=PCI_BUS_ID`).
/// `MOQUI_QWEN4_KV`: the attention cache's type on the GPU, `f16` (the default), `f32` or `fp8`.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
fn kv_cache_from_env() -> moqui_ml::tensor::DType {
    let name = std::env::var("MOQUI_QWEN4_KV").unwrap_or_else(|_| "f16".to_string());
    moqui_ml::ops::qwen4::KvCache::parse(&name)
        .unwrap()
        .dtype(true)
        .unwrap()
}

/// `MOQUI_QWEN4_SPLIT=<ordinal>:<layers>`: a second GPU holding the first layers whole.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
fn split_from_env() -> Option<(Device, usize)> {
    let v = std::env::var("MOQUI_QWEN4_SPLIT").ok()?;
    let (o, n) = v.split_once(':')?;
    let ordinal: usize = o.parse().ok()?;
    let device = if on_vulkan() {
        moqui_ml::device::device(moqui_ml::device::DeviceKind::parse(&format!("vulkan:{ordinal}")).unwrap()).unwrap()
    } else {
        Device::from_candle(&candle_core::Device::new_cuda(ordinal).unwrap())
    };
    Some((device, n.parse().ok()?))
}

#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB), a GPU and about 20 GB of memory"]
fn agrees_on_gpu() {
    let placement = placed(ONE_GPU_CPU_LAYERS, false);
    let device = placement.device.clone();
    let started = std::time::Instant::now();
    let model = Qwen4::load_on(&body(), Some(&engram()), &placement).unwrap();
    println!(
        "loaded on {} with {} layers' experts on the CPU in {:.1}s",
        gpu_name(),
        placement.cpu_expert_layers,
        started.elapsed().as_secs_f32()
    );
    for r in references() {
        // The GPU kernels quantize activations as llama.cpp's GPU kernels do (Q8_1), not as its CPU run did.
        let lp = agrees(&model, r, 0.35);
        let mut order: Vec<u32> = (0..lp.len() as u32).collect();
        order.sort_by(|&a, &b| lp[b as usize].total_cmp(&lp[a as usize]));
        let top: Vec<(u32, f32)> = order[..5].iter().map(|&t| (t, lp[t as usize])).collect();
        println!("  top 5  {top:?}\n  llama  {:?}", r.top);
        println!("{}: agrees", r.name);
    }
    // Timing: the code prompt, then 64 tokens chosen greedily.
    let mut state = model.state(4096).unwrap();
    candle_core::vulkan::reset_fallback_counts();
    let started = std::time::Instant::now();
    let mut logits = model.forward(references()[1].prompt, &mut state).unwrap();
    device.synchronize().unwrap();
    let prefill = started.elapsed().as_secs_f32();
    if on_vulkan() {
        // The ops of the prompt that ran on the CPU through a round trip: what is left to port.
        println!(
            "Vulkan fallbacks in the prompt: {:?}",
            candle_core::vulkan::fallback_counts()
        );
        candle_core::vulkan::reset_fallback_counts();
    }
    let started = std::time::Instant::now();
    for _ in 0..64 {
        let next = logits
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i as u32)
            .unwrap();
        logits = model.forward(&[next], &mut state).unwrap();
    }
    let decode = started.elapsed().as_secs_f32();
    println!(
        "prefill {} tokens {:.3}s ({:.0} tok/s); decode 64 tokens {:.2}s ({:.1} tok/s)",
        references()[1].prompt.len(),
        prefill,
        references()[1].prompt.len() as f32 / prefill,
        decode,
        64.0 / decode
    );
    if on_vulkan() {
        // Those of the 64 decode steps.
        println!(
            "Vulkan fallbacks in 64 decode steps: {:?}",
            candle_core::vulkan::fallback_counts()
        );
    }
}

/// Decoding alone on a GPU, for a profiler (`nsys profile`): the code prompt, then `MOQUI_QWEN4_TOKENS` (32) greedy
/// tokens, with the placement of [`agrees_on_gpu`].
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB), a GPU and about 20 GB of memory"]
fn decode_on_gpu() {
    let placement = placed(ONE_GPU_CPU_LAYERS, false);
    let device = placement.device.clone();
    let loading = std::time::Instant::now();
    let model = Qwen4::load_on(&body(), Some(&engram()), &placement).unwrap();
    println!(
        "load {:.2}s, {:.2} GiB mapped; {}",
        loading.elapsed().as_secs_f32(),
        model.mapped_bytes() as f64 / (1u64 << 30) as f64,
        rss()
    );
    if std::env::var_os("MOQUI_QWEN4_COLD_ENGRAM").is_some() {
        // The engram out of the page cache, as on a machine whose RAM went to other things.
        let code = format!(
            "import os; fd = os.open({:?}, os.O_RDONLY); os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)",
            engram().display().to_string()
        );
        assert!(std::process::Command::new("python3")
            .args(["-I", "-c", &code])
            .status()
            .unwrap()
            .success());
    }
    let n = env("MOQUI_QWEN4_TOKENS", 32);
    let prefill = env("MOQUI_QWEN4_PREFILL", 0);
    if prefill > 0 {
        // A long prompt: the two references' tokens over and over.
        let prompt: Vec<u32> = references()
            .iter()
            .flat_map(|r| r.prompt.iter().copied())
            .cycle()
            .take(prefill)
            .collect();
        let mut state = model.state(4096).unwrap();
        model.forward(&prompt[..16], &mut state).unwrap();
        let mut state = model.state(4096).unwrap();
        let started = std::time::Instant::now();
        model.forward(&prompt, &mut state).unwrap();
        let took = started.elapsed().as_secs_f32();
        println!(
            "prefill {prefill} tokens {took:.2}s ({:.0} tok/s)",
            prefill as f32 / took
        );
    }
    let mut state = model.state(4096).unwrap();
    let first = std::time::Instant::now();
    let mut logits = model.forward(references()[1].prompt, &mut state).unwrap();
    println!(
        "the code prompt ({} tokens) {:.2}s; {}",
        references()[1].prompt.len(),
        first.elapsed().as_secs_f32(),
        rss()
    );
    let argmax = |l: &[f32]| {
        l.iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i as u32)
            .unwrap()
    };
    // Warm up: candle repacks a CPU expert's weights at its first use, and loads kernels at theirs.
    for _ in 0..32 {
        logits = model.forward(&[argmax(&logits)], &mut state).unwrap();
    }
    let started = std::time::Instant::now();
    for _ in 0..n {
        logits = model.forward(&[argmax(&logits)], &mut state).unwrap();
    }
    let decode = started.elapsed().as_secs_f32();
    println!(
        "decode {n} tokens {decode:.2}s ({:.1} tok/s); {}",
        n as f32 / decode,
        rss()
    );
    if on_vulkan() {
        println!(
            "Vulkan fallbacks since the load: {:?}",
            candle_core::vulkan::fallback_counts()
        );
    }
    if let Some(stats) = model.engram.as_ref().and_then(|e| e.table.cache_stats()) {
        println!("engram cache: hit rate {:.1}%", stats.hit_rate() * 100.0);
    }

    // Where the time goes: synchronized at each traced point, summed by the kind of span it ends; for a prompt when
    // MOQUI_QWEN4_PREFILL is set, and for each decoded token.
    if std::env::var_os("MOQUI_QWEN4_PROFILE").is_some() {
        let spans = |tokens: &[u32], state: &mut moqui_ml::ops::qwen4::Qwen4State| {
            let mut spans: std::collections::BTreeMap<String, f64> = std::collections::BTreeMap::new();
            let mut last = std::time::Instant::now();
            let mut trace = |name: &str, _t: &moqui_ml::tensor::Tensor| {
                device.synchronize().unwrap();
                let now = std::time::Instant::now();
                let kind = name.split('-').next().unwrap_or(name).to_string();
                let layer: usize = name.rsplit('-').next().and_then(|l| l.parse().ok()).unwrap_or(99);
                let kind = match kind.as_str() {
                    "ffn_out" if layer < placement.cpu_expert_layers => "ffn_out (cpu experts)".to_string(),
                    "ffn_out" => "ffn_out (gpu experts)".to_string(),
                    _ => kind,
                };
                *spans.entry(kind).or_default() += (now - last).as_secs_f64();
                last = now;
            };
            let logits = model.forward_traced(tokens, state, &mut trace).unwrap();
            *spans.entry("(after the head)".into()).or_default() += last.elapsed().as_secs_f64();
            (logits, spans)
        };
        let show = |what: &str, spans: &std::collections::BTreeMap<String, f64>, per: f64| {
            let total: f64 = spans.values().sum();
            println!(
                "{what}: {:.1} ms{}, synchronized at each point:",
                total * 1000.0 / per,
                if per > 1.0 { "/token" } else { "" }
            );
            for (k, v) in spans {
                println!("  {k:>24} {:8.2} ms", v * 1000.0 / per);
            }
        };
        if prefill > 0 {
            let prompt: Vec<u32> = references()
                .iter()
                .flat_map(|r| r.prompt.iter().copied())
                .cycle()
                .take(prefill)
                .collect();
            let mut state = model.state(4096).unwrap();
            let (_, sp) = spans(&prompt, &mut state);
            show(&format!("prefill of {prefill}"), &sp, 1.0);
        }
        let mut total: std::collections::BTreeMap<String, f64> = std::collections::BTreeMap::new();
        for _ in 0..n {
            let next = argmax(&logits);
            let (l, sp) = spans(&[next], &mut state);
            logits = l;
            for (k, v) in sp {
                *total.entry(k).or_default() += v;
            }
        }
        show("decode", &total, n as f64);
    }
}

/// The engram cache's hit rates on real text (plans/archive/Qwen4-Local.md §5): `MOQUI_QWEN4_CORPORA` names a JSON object of
/// token id lists (llama.cpp's tokens of prose, code, ...); each list's rows go through caches of several sizes, and
/// the rates are printed for the whole list and for its second half (a warm cache).
#[test]
#[ignore = "needs the Qwen4 GGUF's metadata and a corpus of token ids"]
fn engram_cache_hit_rates() {
    use moqui_ml::ops::qwen4::RowCache;
    let Ok(path) = std::env::var("MOQUI_QWEN4_CORPORA") else {
        panic!("set MOQUI_QWEN4_CORPORA");
    };
    let corpora: std::collections::BTreeMap<String, Vec<u32>> =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let content = Content::read(&mut std::fs::File::open(body()).unwrap()).unwrap();
    let hash = hash(&content);
    let row_bytes = 72;
    let mut all: Vec<u32> = Vec::new();
    for tokens in corpora.values() {
        all.extend(tokens);
    }
    let mut streams: Vec<(String, Vec<u32>)> = corpora.into_iter().collect();
    streams.push(("all, one after another".to_string(), all));
    for (name, tokens) in &streams {
        let rows = NgramHistory::new().rows(&hash, tokens);
        let distinct: std::collections::HashSet<u64> = rows.iter().copied().collect();
        println!(
            "{name}: {} tokens, {} row reads, {} distinct rows",
            tokens.len(),
            rows.len(),
            distinct.len()
        );
        for mb in [64usize, 256, 1024, 2048] {
            let cache = RowCache::new(mb << 20, row_bytes).unwrap();
            let half = rows.len() / 2;
            let mut buf = vec![0u8; 16 * row_bytes];
            for chunk in rows[..half].chunks(16) {
                cache
                    .fetch(chunk, &mut buf[..chunk.len() * row_bytes], |_, _| Ok::<(), ()>(()))
                    .unwrap();
            }
            let first = cache.stats();
            for chunk in rows[half..].chunks(16) {
                cache
                    .fetch(chunk, &mut buf[..chunk.len() * row_bytes], |_, _| Ok::<(), ()>(()))
                    .unwrap();
            }
            let end = cache.stats();
            let warm = (end.hits - first.hits) as f64 / ((end.hits + end.misses) - (first.hits + first.misses)) as f64;
            println!(
                "  {mb:>5} MB ({:>9} rows): hit rate {:.1}% overall, {:.1}% in the second half",
                cache.capacity_rows(),
                end.hit_rate() * 100.0,
                warm * 100.0
            );
        }
    }
}

/// What reading a token's engram rows costs (plans/archive/Qwen4-Local.md §5): the first 4000 tokens of the prose corpus
/// (`MOQUI_QWEN4_CORPORA`), each token's 16 rows gathered on the CPU, with the engram file dropped from the page cache
/// first (Linux, `posix_fadvise`), without a row cache and with one of 256 MB; printed per token.
#[test]
#[ignore = "needs the Qwen4 GGUFs and a corpus of token ids"]
fn engram_read_times() {
    let Ok(path) = std::env::var("MOQUI_QWEN4_CORPORA") else {
        panic!("set MOQUI_QWEN4_CORPORA");
    };
    let corpora: std::collections::BTreeMap<String, Vec<u32>> =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let tokens: Vec<u32> = corpora["prose"].iter().copied().take(4000).collect();
    let content = Content::read(&mut std::fs::File::open(body()).unwrap()).unwrap();
    let hash = hash(&content);
    let engram = engram();
    let drop_page_cache = || {
        let code = format!(
            "import os; fd = os.open({:?}, os.O_RDONLY); os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)",
            engram.display().to_string()
        );
        assert!(std::process::Command::new("python3")
            .args(["-I", "-c", &code])
            .status()
            .unwrap()
            .success());
    };
    let run = |table: &EngramTable, what: &str| {
        let mut history = NgramHistory::new();
        let started = std::time::Instant::now();
        for &t in &tokens {
            let rows = history.rows(&hash, &[t]);
            table.gather(&rows, &Device::Cpu).unwrap();
        }
        let per = started.elapsed().as_secs_f64() * 1e6 / tokens.len() as f64;
        let stats = table
            .cache_stats()
            .map(|s| format!(", hit rate {:.1}%", s.hit_rate() * 100.0))
            .unwrap_or_default();
        println!("{what}: {per:.1} us/token{stats}");
    };
    drop_page_cache();
    let plain = EngramTable::open(&engram).unwrap();
    run(&plain, "no row cache, page cache cold");
    run(&plain, "no row cache, the same tokens again");
    drop_page_cache();
    let cached = EngramTable::open(&engram).unwrap().with_cache(256 << 20);
    run(&cached, "256 MB row cache, page cache cold");
    run(&cached, "256 MB row cache, the same tokens again");
}

/// The placement plans for several devices (plans/archive/Qwen4-Local.md §5), from the body's header alone: an 8 GB GPU,
/// this box's 16 GB ones (as much as is free on cuda:0 when built with CUDA), and an M1 Pro's Metal (about 24 GB).
#[test]
#[ignore = "needs the Qwen4 GGUF's header"]
fn placement_plans() {
    use moqui_ml::ops::qwen4::{ModelSizes, PlacementConfig, Plan};
    let gib = 1u64 << 30;
    for quant in ["UD-Q4_K_XL", "UD-IQ4_NL"] {
        let sizes = ModelSizes::read(&shard(quant, 1)).unwrap();
        println!(
            "{quant}: dense {:.2} GB, experts {:.2} GB ({:.2} GB a layer at most), kv {} B a token, state {:.0} MB",
            sizes.dense as f64 / gib as f64,
            sizes.experts.iter().sum::<u64>() as f64 / gib as f64,
            *sizes.experts.iter().max().unwrap() as f64 / gib as f64,
            sizes.kv_per_token,
            sizes.state as f64 / (1 << 20) as f64
        );
        for (what, budget) in [
            ("8 GB GPU", 8 * gib - gib),
            ("12 GB GPU", 12 * gib - gib),
            ("16 GB GPU", 16 * gib - gib),
            ("M1 Pro Metal, 24 GB", 24 * gib),
        ] {
            let config = PlacementConfig {
                device_memory: Some(budget),
                ..PlacementConfig::default()
            };
            match Plan::new(&config, &sizes, None) {
                Ok(plan) => println!("  {what}: {}", plan.describe()),
                Err(e) => println!("  {what}: {e}"),
            }
        }
    }
}

/// A prompt on the CPU alone, as on a machine without a GPU: `MOQUI_QWEN4_PREFILL` (512) tokens, timed once whole and
/// once with the time between traced points summed by their kind; then `MOQUI_QWEN4_TOKENS` (32) greedy tokens.
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB) and about 24 GB of memory"]
fn prefill_on_cpu() {
    let model = Qwen4::load(&body(), Some(&engram())).unwrap();
    let prefill = env("MOQUI_QWEN4_PREFILL", 512);
    let prompt: Vec<u32> = references()
        .iter()
        .flat_map(|r| r.prompt.iter().copied())
        .cycle()
        .take(prefill)
        .collect();
    // Warm up: candle repacks weights at their first use.
    model.forward(&prompt[..64], &mut model.state(4096).unwrap()).unwrap();
    let mut state = model.state(4096).unwrap();
    let started = std::time::Instant::now();
    model.forward(&prompt, &mut state).unwrap();
    let took = started.elapsed().as_secs_f32();
    println!(
        "prefill {prefill} tokens on the CPU {took:.2}s ({:.0} tok/s)",
        prefill as f32 / took
    );
    // Then greedy decoding, after a warm-up.
    let argmax = |l: &[f32]| {
        l.iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i as u32)
            .unwrap()
    };
    let mut logits = model.forward(&prompt[..1], &mut state).unwrap();
    for _ in 0..8 {
        logits = model.forward(&[argmax(&logits)], &mut state).unwrap();
    }
    let n = env("MOQUI_QWEN4_TOKENS", 32);
    let started = std::time::Instant::now();
    for _ in 0..n {
        logits = model.forward(&[argmax(&logits)], &mut state).unwrap();
    }
    let took = started.elapsed().as_secs_f32();
    println!("decode {n} tokens on the CPU {took:.2}s ({:.1} tok/s)", n as f32 / took);

    let mut spans: std::collections::BTreeMap<String, f64> = std::collections::BTreeMap::new();
    let mut last = std::time::Instant::now();
    let mut trace = |name: &str, _t: &moqui_ml::tensor::Tensor| {
        let now = std::time::Instant::now();
        let kind = name.split('-').next().unwrap_or(name).to_string();
        *spans.entry(kind).or_default() += (now - last).as_secs_f64();
        last = now;
    };
    model
        .forward_traced(&prompt, &mut model.state(4096).unwrap(), &mut trace)
        .unwrap();
    for (k, v) in &spans {
        println!("  {k:>24} {:8.1} ms", v * 1000.0);
    }
}

/// Loads with the default placement on the GPU and runs a 512-token prompt and 64 tokens: the plan
/// fits what the device has, and the device memory the weights, the state and the prompt took is shown.
/// `MOQUI_QWEN4_CPU_EXPERT_LAYERS` overrides the plan's count of layers on the CPU, `MOQUI_QWEN4_PREFILL_CHUNK` the prompt's
/// chunk (512); `MOQUI_QWEN4_SECOND_CUDA` names a second GPU for the first layers.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB), a GPU and about 20 GB of memory"]
fn default_placement_on_gpu() {
    use moqui_ml::ops::qwen4::PlacementConfig;
    let config = PlacementConfig {
        device: gpu_name(),
        cpu_expert_layers: std::env::var("MOQUI_QWEN4_CPU_EXPERT_LAYERS")
            .ok()
            .and_then(|v| v.parse().ok()),
        prefill_chunk: std::env::var("MOQUI_QWEN4_PREFILL_CHUNK")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(512),
        context: env("MOQUI_QWEN4_CONTEXT", 8192),
        mtp: std::env::var_os("MOQUI_QWEN4_MTP").is_some(),
        kv_cache: moqui_ml::ops::qwen4::KvCache::parse(&std::env::var("MOQUI_QWEN4_KV").unwrap_or("auto".into()))
            .unwrap(),
        second_device: std::env::var("MOQUI_QWEN4_SECOND_CUDA")
            .ok()
            .map(|o| format!("cuda:{o}")),
        ..PlacementConfig::default()
    };
    let device = gpu();
    let free = || free_gib(&device);
    let before = free();
    let (model, plan) = Qwen4::load_with(&body(), Some(&engram()), &config, true).unwrap();
    println!("plan: {}", plan.describe());
    let loaded = free();
    let prompt: Vec<u32> = references()
        .iter()
        .flat_map(|r| r.prompt.iter().copied())
        .cycle()
        .take(512)
        .collect();
    let mut state = model.state(config.context).unwrap();
    let with_state = free();
    // The least that is free while the prompt runs, read from another thread.
    let running = std::sync::atomic::AtomicBool::new(true);
    let started = std::time::Instant::now();
    let (mut logits, prefill, least) = std::thread::scope(|s| {
        let least = s.spawn(|| {
            let mut least = u64::MAX;
            while running.load(std::sync::atomic::Ordering::Relaxed) {
                let now = moqui_ml::device::gpu_memory(&device).and_then(|m| m.available_bytes);
                least = least.min(now.unwrap_or(u64::MAX));
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            least as f64 / (1u64 << 30) as f64
        });
        let logits = model.forward(&prompt, &mut state);
        let took = started.elapsed().as_secs_f32();
        running.store(false, std::sync::atomic::Ordering::Relaxed);
        (logits.unwrap(), took, least.join().unwrap())
    });
    println!(
        "device memory: {before:.2} GiB free before the load; the weights took {:.2}, the state {:.2}, the prompt {:.2} at its peak \
         and {:.2} after it",
        before - loaded,
        loaded - with_state,
        with_state - least,
        with_state - free()
    );
    let started = std::time::Instant::now();
    for _ in 0..64 {
        let next = logits
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i as u32)
            .unwrap();
        logits = model.forward(&[next], &mut state).unwrap();
    }
    let decode = started.elapsed().as_secs_f32();
    println!(
        "prefill 512 tokens {prefill:.2}s ({:.0} tok/s); decode 64 tokens {decode:.2}s ({:.1} tok/s)",
        512.0 / prefill,
        64.0 / decode
    );
}

/// A checked call stepped back to after its first tokens: the next token's logits do not depend on the token thrown
/// away (to the bit), and are what a call of only the kept tokens gives (to the batched kernels' rounding).
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB) and a GPU"]
fn rollback_on_gpu() {
    let placement = placed(0, false);
    let model = Qwen4::load_on(&body(), Some(&engram()), &placement).unwrap();
    let prompt = references()[1].prompt;
    let (x, y, w) = (
        references()[1].generated[0],
        references()[1].generated[1],
        references()[1].generated[2],
    );
    let after = |checked: &[u32], keep: usize| {
        let mut state = model.state(4096).unwrap();
        model.forward(prompt, &mut state).unwrap();
        model.forward_checked(checked, &mut state).unwrap();
        model.rollback(&mut state, keep).unwrap();
        model.forward(&[w], &mut state).unwrap()
    };
    let a = after(&[x, y, 1000], 2);
    let b = after(&[x, y, 7], 2);
    assert_eq!(a, b, "the thrown-away token changed what follows");
    let c = after(&[x, y], 2);
    let diff = a.iter().zip(&c).fold(0f32, |m, (p, q)| m.max((p - q).abs()));
    println!("stepped back against checked alone: logits differ by at most {diff:.4}");
    assert!(diff < 0.1, "stepped back {diff} from a call of the kept tokens alone");
    // And to after the first token only: the same whatever was thrown away, and against a call of it alone (a single
    // token's kernels, which round otherwise) the same choice.
    let d = after(&[x, y, 1000], 1);
    assert_eq!(d, after(&[x, 5, 6], 1), "the thrown-away tokens changed what follows");
    let e = after(&[x], 1);
    let top = |l: &[f32]| (0..l.len()).fold(0, |b, i| if l[i] > l[b] { i } else { b });
    let diff = d.iter().zip(&e).fold(0f32, |m, (p, q)| m.max((p - q).abs()));
    println!(
        "stepped back to one token against it alone: top {} ({:.3}) and {} ({:.3}), logits differ by at most {diff:.4}",
        top(&d),
        d[top(&d)],
        top(&e),
        e[top(&e)]
    );
    assert_eq!(top(&d), top(&e));
}

/// Greedy decoding with the MTP block drafting (`MOQUI_QWEN4_SPLIT` and `MOQUI_QWEN4_CPU_EXPERT_LAYERS` place the
/// model as for `decode_on_gpu`; `MOQUI_QWEN4_MTP` loads the block there too): for each reference prompt, `MOQUI_QWEN4_TOKENS`
/// (128) tokens decoded a token at a time and with 1, 2 and 3 drafts a step. The drafted runs give the same tokens, up to
/// a near-tie the check's batched kernels round otherwise (where the run's tokens may part): shown with the drafts'
/// acceptance and each run's speed.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB) and a GPU"]
fn mtp_on_gpu() {
    let placement = placed(0, true);
    let mut model = Qwen4::load_on(&body(), Some(&engram()), &placement).unwrap();
    model.prefill_chunk = 512;
    let n = env("MOQUI_QWEN4_TOKENS", 128);
    let argmax = |l: &[f32]| (0..l.len()).fold(0, |b, i| if l[i] > l[b] { i } else { b }) as u32;
    for r in references() {
        // Warm, then the plain run, timed after its prompt.
        model.generate_mtp(r.prompt, 4, 1, 4096).unwrap();
        let prompt_s = {
            let started = std::time::Instant::now();
            model.generate_mtp(r.prompt, 1, 1, 4096).unwrap();
            started.elapsed().as_secs_f32()
        };
        let mut state = model.state(4096).unwrap();
        let mut logits = model.forward(r.prompt, &mut state).unwrap();
        let started = std::time::Instant::now();
        let mut plain = Vec::with_capacity(n);
        let mut margins = Vec::new();
        while plain.len() < n {
            let next = argmax(&logits);
            let second = (0..logits.len())
                .filter(|&i| i as u32 != next)
                .fold(f32::MIN, |m, i| m.max(logits[i]));
            margins.push(logits[next as usize] - second);
            plain.push(next);
            if plain.len() < n {
                logits = model.forward(&[next], &mut state).unwrap();
            }
        }
        let plain_rate = (n - 1) as f32 / started.elapsed().as_secs_f32();
        println!("{}: plain {plain_rate:.1} tok/s", r.name);
        for drafts in 1..=3 {
            let started = std::time::Instant::now();
            let (got, stats) = model.generate_mtp(r.prompt, n, drafts, 4096).unwrap();
            let took = started.elapsed().as_secs_f32();
            let same = got.iter().zip(&plain).take_while(|(a, b)| a == b).count();
            println!(
                "  {drafts} drafts: {:.1} tok/s after the prompt, {} steps, {}/{} drafts accepted ({:.0}%), the first {same} of {n} tokens as the plain run's",
                (n - 1) as f32 / (took - prompt_s),
                stats.steps,
                stats.accepted,
                stats.drafted,
                100.0 * stats.accepted as f32 / stats.drafted.max(1) as f32
            );
            // The drafts are the block's work: most of them right.
            assert!(
                stats.accepted * 2 > stats.drafted,
                "{drafts} drafts: {} of {} accepted",
                stats.accepted,
                stats.drafted
            );
            // Where the runs part, the plain run's two best were close (the check's batched kernels round otherwise; an fp8
            // cache rounds a key or value they differ in by a whole step, a sixteenth of it, so further).
            let near = if model.kv_cache == moqui_ml::tensor::DType::F8E4M3 {
                1.0
            } else {
                0.5
            };
            if same < n {
                println!(
                    "    parted at {same}: the plain run's {} by {:.3} over the next, the drafted run's {}",
                    plain[same], margins[same], got[same]
                );
                assert!(
                    margins[same] < near,
                    "parted at {same} where the plain run's choice led by {}",
                    margins[same]
                );
            }
        }
    }
    // Sampling (the model card's thinking settings, MOQUI_QWEN4_TEMP for another temperature): plain, then drafting;
    // a seed gives the same tokens again.
    let sample = moqui_ml::ops::SampleOptions {
        temperature: std::env::var("MOQUI_QWEN4_TEMP")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1.0),
        top_k: Some(20),
        top_p: Some(0.95),
        ..Default::default()
    };
    for r in references() {
        for drafts in 0..=3 {
            let opts = moqui_ml::ops::qwen4::GenerateOptions {
                sample,
                mtp_drafts: drafts,
                seed: 42,
            };
            let started = std::time::Instant::now();
            let (got, stats) = model.generate(r.prompt, n, &opts, 4096).unwrap();
            let took = started.elapsed().as_secs_f32();
            println!(
                "{} sampled at {}, {drafts} drafts: {:.1} tok/s with the prompt, {}/{} drafts accepted ({:.0}%)",
                r.name,
                sample.temperature,
                n as f32 / took,
                stats.accepted,
                stats.drafted,
                100.0 * stats.accepted as f32 / stats.drafted.max(1) as f32
            );
            if drafts == 2 {
                let (again, _) = model.generate(r.prompt, n, &opts, 4096).unwrap();
                assert_eq!(again, got, "a seed's tokens again");
            }
        }
    }
}

/// Parking (`Context::park`, `Parked::resume`): a conversation past QSA's 2048 positions (`testdata/qwen4/long_3000.json`,
/// `MOQUI_QWEN4_LONG=12000` for 12000) is parked with its snapshot where its messages end, another conversation runs in the same caches, and the first is
/// resumed: it goes on sampling, drafts and all, as a run never parked does (to the token), and so does its snapshot.
/// The placement as `mtp_on_gpu`'s (`MOQUI_QWEN4_SPLIT`, `MOQUI_QWEN4_KV`).
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB) and a GPU"]
fn parks_on_gpu() {
    let reference = long_reference(env("MOQUI_QWEN4_LONG", 3000));
    let long = prompt_of(&reference);
    let placement = placed(0, true);
    let mut model = Qwen4::load_on(&body(), Some(&engram()), &placement).unwrap();
    model.prefill_chunk = 512;
    let opts = moqui_ml::ops::SampleOptions {
        temperature: 1.0,
        top_k: Some(20),
        top_p: Some(0.95),
        ..Default::default()
    };
    let (cut, n) = (long.len() - 500, 48);
    let max_len = long.len() + 2 * n + 64;
    let decode = |c: &mut moqui_ml::ops::qwen4::Context, until: usize, out: &mut Vec<u32>| {
        while out.len() < until {
            out.extend(c.step(&model, &opts, 2).unwrap());
        }
    };
    // Never parked: the messages to `cut`, the rest, then 2n tokens; and from the snapshot at `cut` the rest again.
    let (want, want_again) = {
        let root = model.context(max_len, 7).unwrap();
        let mut whole = root.snapshot().unwrap();
        whole.prefill(&model, &long[..cut]).unwrap();
        let mut at_cut = whole.snapshot().unwrap();
        whole.prefill(&model, &long[cut..]).unwrap();
        let mut want = Vec::new();
        decode(&mut whole, 2 * n, &mut want);
        at_cut.prefill(&model, &long[cut..]).unwrap();
        let mut want_again = Vec::new();
        decode(&mut at_cut, n, &mut want_again);
        (want, want_again)
    };

    // Parked after n tokens, with its snapshot; another conversation in the same caches; resumed.
    let root = model.context(max_len, 7).unwrap();
    let mut a = root.snapshot().unwrap();
    a.prefill(&model, &long[..cut]).unwrap();
    let base = a.snapshot().unwrap();
    a.prefill(&model, &long[cut..]).unwrap();
    let mut got = Vec::new();
    decode(&mut a, n, &mut got);
    let started = std::time::Instant::now();
    let parked = a.park(&model, None).unwrap();
    let parked_base = base.park(&model, Some(&parked)).unwrap();
    let park_s = started.elapsed().as_secs_f32();
    assert!(
        parked_base.shares_caches(&parked),
        "the snapshot takes the conversation's copy of the caches"
    );
    println!(
        "parked {} and {} tokens in {park_s:.3}s: caches {:.1} MB, states {:.1} and {:.1} MB",
        parked.len(),
        parked_base.len(),
        parked.cache_bytes() as f64 / 1e6,
        parked.bytes() as f64 / 1e6,
        parked_base.bytes() as f64 / 1e6
    );
    drop((a, base));
    let mut other = root.snapshot().unwrap();
    other.prefill(&model, references()[0].prompt).unwrap();
    let mut out = Vec::new();
    decode(&mut other, n, &mut out);
    drop(other);
    let started = std::time::Instant::now();
    let mut a = parked.resume(&model, &root).unwrap();
    println!("resumed in {:.3}s", started.elapsed().as_secs_f32());
    decode(&mut a, 2 * n, &mut got);
    got.truncate(2 * n);
    assert_eq!(
        got,
        want[..2 * n],
        "the resumed conversation goes on as one never parked"
    );
    // Its snapshot, resumed after the conversation went on in the caches past it.
    let mut b = parked_base.resume(&model, &root).unwrap();
    b.prefill(&model, &long[cut..]).unwrap();
    let mut again = Vec::new();
    decode(&mut b, n, &mut again);
    again.truncate(n);
    assert_eq!(
        again,
        want_again[..n],
        "the resumed snapshot goes on as one never parked"
    );
}

/// Batched decoding (`Context::step_many`): several contexts, each with its own caches, stepped together, the model run
/// once a step over all of their tokens. Each context's tokens against the same context stepped alone (the batched
/// kernels round otherwise, so a run may part at a near tie), and the tokens a second over the batch against one
/// context's. Greedy and sampled, two drafts a step; `MOQUI_QWEN4_BATCH` contexts (4) of the reference prompts and
/// `testdata/qwen4/long_3000.json`. The placement as `mtp_on_gpu`'s.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB) and a GPU"]
fn batches_on_gpu() {
    use moqui_ml::ops::qwen4::Context;
    let reference = long_reference(3000);
    let long = prompt_of(&reference);
    let placement = placed(0, true);
    let mut model = Qwen4::load_on(&body(), Some(&engram()), &placement).unwrap();
    model.prefill_chunk = 512;
    let b = env("MOQUI_QWEN4_BATCH", 4);
    let n = env("MOQUI_QWEN4_TOKENS", 128);
    let prompts: Vec<&[u32]> = (0..b)
        .map(|i| match i % 3 {
            0 => references()[0].prompt,
            1 => references()[1].prompt,
            _ => &long[..],
        })
        .collect();
    let max_len = long.len() + n + 64;
    let contexts: Vec<Context> = (0..b).map(|i| model.context(max_len, 7 + i as u64).unwrap()).collect();
    for (name, temperature) in [("greedy", 0.0), ("sampled", 1.0)] {
        let opts = moqui_ml::ops::SampleOptions {
            temperature,
            top_k: Some(20),
            top_p: Some(0.95),
            ..Default::default()
        };
        let fresh = |i: usize| {
            let mut c = contexts[i].snapshot().unwrap();
            c.prefill(&model, prompts[i]).unwrap();
            c
        };
        // Each alone.
        let mut alone = Vec::new();
        let mut alone_s = 0f32;
        for i in 0..b {
            let mut c = fresh(i);
            let started = std::time::Instant::now();
            let mut out = Vec::new();
            while out.len() < n {
                out.extend(c.step(&model, &opts, 2).unwrap());
            }
            alone_s += started.elapsed().as_secs_f32();
            out.truncate(n);
            alone.push(out);
        }
        // Together.
        let mut cs: Vec<Context> = (0..b).map(fresh).collect();
        let mut outs: Vec<Vec<u32>> = vec![Vec::new(); b];
        let started = std::time::Instant::now();
        let mut steps = 0;
        while outs.iter().any(|o| o.len() < n) {
            let mut batch: Vec<(&mut Context, &moqui_ml::ops::SampleOptions, usize)> = cs
                .iter_mut()
                .zip(&outs)
                .filter(|(_, o)| o.len() < n)
                .map(|(c, _)| (c, &opts, 2))
                .collect();
            let got = Context::step_many(&model, &mut batch).unwrap();
            drop(batch);
            let mut g = got.into_iter();
            for o in outs.iter_mut().filter(|o| o.len() < n) {
                o.extend(g.next().unwrap());
            }
            steps += 1;
        }
        let together_s = started.elapsed().as_secs_f32();
        let same: Vec<usize> = outs
            .iter_mut()
            .zip(&alone)
            .map(|(o, a)| {
                o.truncate(n);
                o.iter().zip(a).take_while(|(x, y)| x == y).count()
            })
            .collect();
        println!(
            "{name}, {b} contexts: alone {:.1} tok/s in all, together {:.1} ({steps} steps); each the same as alone for {same:?} of {n}",
            (b * n) as f32 / alone_s,
            (b * n) as f32 / together_s
        );
        if temperature == 0.0 {
            // up to the France prompt's near tie at its fifth token
            assert!(same.iter().all(|&k| k >= 4), "{same:?}");
        }
    }
}

/// A long prompt beside a reply (plans/archive/Qwen4-Local.md §6, "A long prompt holds up the others' replies"): one context
/// decoding (greedy, two drafts a step) while another's prompt of `MOQUI_QWEN4_LONG_PROMPT` tokens (32768:
/// `testdata/qwen4/long_12000.json`'s text over and over) is queued and run a piece a step in the same calls of the
/// model (`Context::queue`, `Context::step_many`). The decoder's tokens keep coming (its longest wait between steps
/// under a second, where a prompt run whole holds it for the prompt's many seconds); each context's tokens as when it
/// runs alone, up to a near tie (the batched kernels round otherwise), and the long one's log probabilities after its
/// prompt within [`TIE`] of a whole prefill's. Shows the prompt's time against a lone prefill's, and alone through the
/// queue, which runs the chunks a prefill does: the same tokens to the bit. Then a row beside a piece against it alone
/// (within [`TIE`]), three prompts queued at once (the shortest first, one waiting for room), and a prompt queued
/// behind a pending token as a prefill of it, to the bit. The placement as `mtp_on_gpu`'s.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB) and a GPU"]
fn long_prompt_beside_decoding_on_gpu() {
    use moqui_ml::ops::qwen4::Context;
    use std::time::Instant;
    let text = prompt_of(&long_reference(12000));
    let len = env("MOQUI_QWEN4_LONG_PROMPT", 32768);
    let long: Vec<u32> = text.iter().copied().cycle().take(len).collect();
    let short = references()[0].prompt;
    let placement = placed(0, true);
    let mut model = Qwen4::load_on(&body(), Some(&engram()), &placement).unwrap();
    model.prefill_chunk = 512;
    let opts = moqui_ml::ops::SampleOptions {
        temperature: 0.0,
        ..Default::default()
    };
    // the decoder's tokens and the long one's checked against their runs alone
    let (n, m) = (64, 32);
    let root_a = model.context(short.len() + 8192, 1).unwrap();
    let root_b = model.context(len + 256, 2).unwrap();
    let step = |c: &mut Context, out: &mut Vec<u32>| out.extend(c.step(&model, &opts, 2).unwrap());
    let top = |lp: &[f32]| (0..lp.len()).fold(0, |b, i| if lp[i] > lp[b] { i } else { b });

    // Each alone: the decoder, then the long prompt prefilled whole, then queued and stepped alone.
    let mut a = root_a.snapshot().unwrap();
    a.prefill(&model, short).unwrap();
    let mut want_a = Vec::new();
    let started = Instant::now();
    while want_a.len() < n {
        step(&mut a, &mut want_a);
    }
    let alone_tps = want_a.len() as f32 / started.elapsed().as_secs_f32();
    want_a.truncate(n);
    // each run's context let go before the next (a check's recorded states are a few hundred MB)
    drop(a);
    let mut b = root_b.snapshot().unwrap();
    let started = Instant::now();
    b.prefill(&model, &long).unwrap();
    let whole = log_softmax(&b.logits(&model).unwrap());
    let whole_s = started.elapsed().as_secs_f32();
    let mut want_b = Vec::new();
    while want_b.len() < m {
        step(&mut b, &mut want_b);
    }
    want_b.truncate(m);
    drop(b);
    let mut b = root_b.snapshot().unwrap();
    let started = Instant::now();
    b.queue(&long).unwrap();
    let mut steps_alone = 0;
    while b.queued() > 0 {
        assert!(Context::step_many(&model, &mut [(&mut b, &opts, 2)]).unwrap()[0].is_empty());
        steps_alone += 1;
    }
    let queued = log_softmax(&b.logits(&model).unwrap());
    let queued_s = started.elapsed().as_secs_f32();
    let mut got_b = Vec::new();
    while got_b.len() < m {
        step(&mut b, &mut got_b);
    }
    got_b.truncate(m);
    assert_eq!(got_b, want_b, "queued alone, the same tokens as a whole prefill's");
    assert_eq!(queued, whole, "queued alone, the same chunks as a whole prefill's");
    drop(b);
    let free = |what: &str| {
        let second = placement.split.as_ref().map(|(d, _)| free_gib(d));
        println!(
            "  free {what}: {:.2} GiB, {second:.2?} on the second GPU",
            free_gib(&placement.device)
        );
    };
    free("before together");

    // Together: the decoder going, then the long prompt queued beside it.
    let mut a = root_a.snapshot().unwrap();
    a.prefill(&model, short).unwrap();
    let mut got_a = Vec::new();
    while got_a.len() < 8 {
        step(&mut a, &mut got_a);
    }
    // the decoder's tokens before the prompt, stepped alone
    let ahead = got_a.len();
    let mut b = root_b.snapshot().unwrap();
    b.queue(&long).unwrap();
    let (mut during, mut steps, mut longest) = (0, 0, 0f32);
    let started = Instant::now();
    let mut last = started;
    while b.queued() > 0 {
        let a_goes = a.max_len() > a.len() + 16;
        let got = if a_goes {
            Context::step_many(&model, &mut [(&mut a, &opts, 2), (&mut b, &opts, 2)]).unwrap()
        } else {
            Context::step_many(&model, &mut [(&mut b, &opts, 2)]).unwrap()
        };
        if a_goes {
            assert!(!got[0].is_empty(), "the decoder gets tokens at every step");
            during += got[0].len();
            got_a.extend(&got[0]);
            let now = Instant::now();
            longest = longest.max((now - last).as_secs_f32());
            last = now;
        }
        steps += 1;
    }
    let pieces = log_softmax(&b.logits(&model).unwrap());
    let together_s = started.elapsed().as_secs_f32();
    let mut got_b = Vec::new();
    while got_b.len() < m {
        let got = Context::step_many(&model, &mut [(&mut a, &opts, 2), (&mut b, &opts, 2)]).unwrap();
        got_a.extend(&got[0]);
        got_b.extend(&got[1]);
    }
    got_a.truncate(n);
    got_b.truncate(m);
    let same = |x: &[u32], y: &[u32]| x.iter().zip(y).take_while(|(p, q)| p == q).count();
    let (same_a, same_b) = (same(&got_a, &want_a), same(&got_b, &want_b));
    drop((a, b));
    // the largest difference of two log softmaxes over the tokens the first gives more than e^-10
    let apart = |x: &[f32], y: &[f32]| {
        (0..y.len())
            .filter(|&i| y[i] > -10.0)
            .map(|i| (x[i] - y[i]).abs())
            .fold(0f32, f32::max)
    };
    let worst = apart(&pieces, &whole);

    // A row beside a prompt's piece, three prompts queued at once (the shortest first): one token after the short
    // prompt, 600 tokens, the long prompt. The first step runs the token and 511 of the 600 in one call, the long one
    // waiting; the token's log probabilities against it run alone.
    let root_c = model.context(1024, 3).unwrap();
    let mut x = root_a.snapshot().unwrap();
    x.prefill(&model, short).unwrap();
    let next = top(&log_softmax(&x.logits(&model).unwrap())) as u32;
    x.queue(&[next]).unwrap();
    assert!(
        x.accept(&model, next).is_err(),
        "no token accepted before the queued prompt runs"
    );
    let mut c = root_c.snapshot().unwrap();
    c.queue(&long[..600]).unwrap();
    let mut b = root_b.snapshot().unwrap();
    b.queue(&long).unwrap();
    let got = Context::step_many(
        &model,
        &mut [(&mut x, &opts, 2), (&mut c, &opts, 2), (&mut b, &opts, 2)],
    )
    .unwrap();
    assert!(got.iter().all(|t| t.is_empty()), "no tokens in a prompt: {got:?}");
    assert_eq!(
        (x.queued(), c.queued(), b.queued()),
        (0, 89, len),
        "the shortest first, the long one waiting"
    );
    let beside = log_softmax(&x.logits(&model).unwrap());
    let got = Context::step_many(&model, &mut [(&mut c, &opts, 2), (&mut b, &opts, 2)]).unwrap();
    assert!(got.iter().all(|t| t.is_empty()));
    assert_eq!(
        (c.queued(), b.queued()),
        (0, len - 423),
        "the rest of the 600, the long one in the room left"
    );
    drop((x, b, c));
    let mut x = root_a.snapshot().unwrap();
    x.prefill(&model, short).unwrap();
    x.prefill(&model, &[next]).unwrap();
    let alone = log_softmax(&x.logits(&model).unwrap());
    drop(x);
    let row = apart(&beside, &alone);
    // its best token alone, how far below its best beside the piece
    let row_gap = beside[top(&beside)] - beside[top(&alone)];
    let top5 = |lp: &[f32]| {
        let mut order: Vec<usize> = (0..lp.len()).collect();
        order.sort_by(|&p, &q| lp[q].total_cmp(&lp[p]));
        order[..5].iter().map(|&i| (i, lp[i])).collect::<Vec<_>>()
    };
    println!(
        "  a row beside a piece, top 5 {:?}; alone {:?}",
        top5(&beside),
        top5(&alone)
    );

    // A prompt queued behind a pending token (a kept conversation's next turn): the same chunks, so the same log
    // probabilities and tokens as a prefill of it.
    let behind = |queued: bool| {
        let mut y = root_a.snapshot().unwrap();
        y.prefill(&model, short).unwrap();
        let mut out = Vec::new();
        while out.len() < 8 {
            step(&mut y, &mut out);
        }
        assert!(y.pending().is_some());
        if queued {
            y.queue(&long[..600]).unwrap();
            while y.queued() > 0 {
                assert!(Context::step_many(&model, &mut [(&mut y, &opts, 2)]).unwrap()[0].is_empty());
            }
        } else {
            y.prefill(&model, &long[..600]).unwrap();
        }
        let lp = log_softmax(&y.logits(&model).unwrap());
        let mut more = Vec::new();
        while more.len() < 16 {
            step(&mut y, &mut more);
        }
        more.truncate(16);
        (lp, more)
    };
    assert_eq!(
        behind(true),
        behind(false),
        "queued behind a pending token, as a prefill of it"
    );
    println!(
        "a prompt of {len} tokens: whole {whole_s:.2}s ({:.0} tok/s); queued alone {queued_s:.2}s ({:.0} tok/s, {steps_alone} steps); beside a decoder {together_s:.2}s ({:.0} tok/s, {steps} steps)",
        len as f32 / whole_s,
        len as f32 / queued_s,
        len as f32 / together_s
    );
    println!(
        "the decoder: alone {alone_tps:.1} tok/s; during the prompt {:.1} tok/s ({during} tokens), its longest wait {:.0} ms",
        during as f32 / together_s,
        longest * 1000.0
    );
    println!(
        "the same as alone: the decoder {same_a} of {n} ({ahead} before the prompt), the long one {same_b} of {m}; its log probabilities after the prompt within {worst:.4} of a whole prefill's; a row beside a piece within {row:.4} of it alone, its best {row_gap:.4} below the best"
    );
    assert!(longest < 1.0, "the decoder waited {longest:.2}s for a step");
    assert_eq!(
        top(&pieces),
        top(&whole),
        "the prompt's next token as a whole prefill's"
    );
    assert!(
        worst < TIE,
        "log probabilities after the pieces {worst} from a whole prefill's"
    );
    // the batched kernels round a row otherwise than one alone, which the model's gates can grow (see FAR)
    assert!(
        row_gap <= TIE,
        "a row beside a piece: its best alone {row_gap} below the best"
    );
    assert!(row < FAR, "a row beside a piece {row} from it alone");
    // the decoder's tokens beside the prompt's pieces, and the long one's after it, as alone up to a near tie
    assert!(
        same_a >= ahead + 8,
        "the decoder as alone for {same_a}, {ahead} of them before the prompt"
    );
    assert!(same_b >= 8, "the long one as alone for {same_b}");
}

/// Past QSA's 2048 positions: 3000 tokens of text (`testdata/qwen4/long_3000.json`; `MOQUI_QWEN4_LONG=12000` for
/// 12000), then llama.cpp's 32 greedy tokens after them fed in, our log probabilities against llama.cpp's (QSA too).
/// `MOQUI_QWEN4_DENSE` runs every position's attention instead, to compare; the placement as `decode_on_gpu`'s
/// (`MOQUI_QWEN4_SPLIT`, `MOQUI_QWEN4_KV`).
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB) and a GPU"]
fn long_context_on_gpu() {
    let reference = long_reference(env("MOQUI_QWEN4_LONG", 3000));
    let prompt = prompt_of(&reference);
    let top: Vec<(u32, f32)> = reference["top"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p[0].as_u64().unwrap() as u32, p[1].as_f64().unwrap() as f32))
        .collect();
    let placement = placed(0, false);
    let mut model = Qwen4::load_on(&body(), Some(&engram()), &placement).unwrap();
    model.prefill_chunk = 512;
    let mut state = model.state(prompt.len() + 64).unwrap();
    let started = std::time::Instant::now();
    let mut lp = log_softmax(&model.forward(&prompt, &mut state).unwrap());
    let took = started.elapsed().as_secs_f32();
    println!(
        "{} tokens in {took:.2}s ({:.0} tok/s), {}",
        prompt.len(),
        prompt.len() as f32 / took,
        if placement.qsa { "QSA" } else { "dense" }
    );
    let mut order: Vec<u32> = (0..lp.len() as u32).collect();
    order.sort_by(|&a, &b| lp[b as usize].total_cmp(&lp[a as usize]));
    let ours: Vec<(u32, f32)> = order[..5].iter().map(|&i| (i, lp[i as usize])).collect();
    println!("  top 5  {ours:?}");
    println!("  llama  {top:?}");
    // llama.cpp's 32 greedy tokens fed in: at each step its token's log probability against ours, and how far it is
    // below our best.
    let generated: Vec<u32> = reference["generated"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap() as u32)
        .collect();
    let steps = reference["steps"].as_array().unwrap();
    let (mut sum, mut worst, mut top1, mut close) = (0f32, 0f32, 0, 0);
    let decode_started = std::time::Instant::now();
    for (step, &next) in generated.iter().enumerate() {
        let theirs = steps[step]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p[0].as_u64().unwrap() as u32 == next)
            .map(|p| p[1].as_f64().unwrap() as f32)
            .unwrap();
        let diff = (lp[next as usize] - theirs).abs();
        let best = lp.iter().cloned().fold(f32::MIN, f32::max);
        let gap = best - lp[next as usize];
        sum += diff;
        worst = worst.max(diff);
        top1 += usize::from(gap == 0.0);
        close += usize::from(gap <= 0.35);
        lp = log_softmax(&model.forward(&[next], &mut state).unwrap());
    }
    let n = generated.len();
    println!(
        "  {n} decode steps after it: {:.1} tok/s (each step's logits read on the host)",
        n as f32 / decode_started.elapsed().as_secs_f32()
    );
    println!(
        "  llama.cpp's {n} tokens: log probabilities within {:.3} of ours on average, {worst:.3} at most; our top {top1} times, within 0.35 of it {close} times",
        sum / n as f32
    );
    assert!(
        close * 10 >= n * 9,
        "llama.cpp's tokens within 0.35 of our best only {close} of {n} times"
    );
    assert!(
        sum / (n as f32) < 0.15,
        "llama.cpp's log probabilities differ from ours by {} on average",
        sum / n as f32
    );
}

/// A needle in a long context: `MOQUI_QWEN4_NEEDLE` names a JSON of a prompt's tokens (a sentence with a code word near
/// its start, about 255k tokens of text after it, then the question) and the answer's tokens. Greedy decoding after it
/// must give the answer: QSA picks the needle's blocks from the whole context. Shows the prompt's and decode's speed and
/// the GPUs' free memory; the placement as `decode_on_gpu`'s (`MOQUI_QWEN4_SPLIT`, `MOQUI_QWEN4_KV`, fp8 for 256k on
/// two cards of 16 GB).
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB), GPU memory for the context and a prompt file (MOQUI_QWEN4_NEEDLE)"]
fn needle_on_gpu() {
    let path = std::env::var("MOQUI_QWEN4_NEEDLE").expect("MOQUI_QWEN4_NEEDLE: the prompt's JSON");
    let file: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let tokens = |k: &str| -> Vec<u32> {
        file[k]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap() as u32)
            .collect()
    };
    let (prompt, answer) = (tokens("prompt"), tokens("answer"));
    let placement = placed(0, false);
    let mut model = Qwen4::load_on(&body(), Some(&engram()), &placement).unwrap();
    model.prefill_chunk = 512;
    let free = |what: &str| {
        let second = placement.split.as_ref().map(|(d, _)| free_gib(d));
        println!(
            "  free {what}: {:.2} GiB{}",
            free_gib(&placement.device),
            second.map_or(String::new(), |g| format!(", and {g:.2} on the second GPU"))
        );
    };
    free("after the load");
    let mut state = model.state(prompt.len() + 64).unwrap();
    free("with the state");
    let started = std::time::Instant::now();
    let mut logits = model.forward(&prompt, &mut state).unwrap();
    let took = started.elapsed().as_secs_f32();
    println!(
        "{} tokens in {took:.1}s ({:.0} tok/s), {:?} cache",
        prompt.len(),
        prompt.len() as f32 / took,
        model.kv_cache
    );
    free("after the prompt");
    let argmax = |l: &[f32]| (0..l.len()).fold(0, |b, i| if l[i] > l[b] { i } else { b }) as u32;
    let n = env("MOQUI_QWEN4_TOKENS", 32).max(answer.len());
    let mut out = Vec::with_capacity(n);
    let started = std::time::Instant::now();
    while out.len() < n {
        let next = argmax(&logits);
        out.push(next);
        if out.len() < n {
            logits = model.forward(&[next], &mut state).unwrap();
        }
    }
    let took = started.elapsed().as_secs_f32();
    println!("decode {n} tokens {took:.2}s ({:.1} tok/s)", (n - 1) as f32 / took);
    println!("  answered {:?}, the needle's {answer:?}", &out[..answer.len()]);
    assert_eq!(out[..answer.len()], answer[..], "the needle's code word not found");
}

/// The chat contract through the session engine (plans/archive/Qwen4-Local.md §5): `ml/qwen4.js` over `ec.ml.Qwen4`, admitted
/// as a model that places itself, on the GPU (with a second CUDA one where there is one). Greedy turns of one conversation
/// (the second going on from the first's kept context), a tool call in Qwen's XML (another conversation, which
/// parks the first), the first's third turn (resumed), a sampled reply with the block drafting, a thinking reply. `MOQUI_QWEN4_CONTEXT` (32768) and `MOQUI_QWEN4_KV` (`auto`) set the context.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB), a GPU and about 20 GB of memory"]
fn chat_on_gpu() {
    use moqui_ml::session::{Chunk, Engine, EngineConfig, EngineHooks, Event, Mode, ModelSpec, Request, Response};
    use moqui_ml::store::need::Need;
    use serde_json::{json, Value};
    use std::time::{Duration, Instant};

    let ml_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml");
    let prompt_dir = ml_dir.join("../prompt");
    let (model_dir, files) = model_files();
    let weights: u64 = files
        .iter()
        .map(|f| std::fs::metadata(model_dir.join(f)).unwrap().len())
        .sum();
    let context: u64 = std::env::var("MOQUI_QWEN4_CONTEXT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(32768);
    let kv = std::env::var("MOQUI_QWEN4_KV").unwrap_or_else(|_| "auto".to_string());
    let spec = ModelSpec {
        id: "qwen4-35b-a3b".to_string(),
        mode: Mode::Chat,
        script: ml_dir.join("qwen4.js"),
        script_sha256: None,
        settings: with_engram(
            json!({"places_itself": true, "max_tokens": context, "kv_cache": kv, "mtp_drafts": 2}),
            &files,
        ),
        dir: model_dir,
        files: files.clone(),
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: Need {
            weights_bytes: weights,
            working_bytes: 8 << 30,
            exact: true,
        },
        dtype: None,
        device: None,
        lib_roots: vec![ml_dir],
    };
    // the mapped bytes admission reads the host's memory with: once loaded, what the model says its plan mapped
    let mapped = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let seen = std::sync::Arc::clone(&mapped);
    let engine = Engine::new(
        EngineConfig {
            max_concurrent: 1,
            device: gpu_kind(),
            call_timeout: Duration::from_secs(600),
            ..EngineConfig::default()
        },
        EngineHooks {
            memory: std::sync::Arc::new(move |bytes| {
                seen.store(bytes, std::sync::atomic::Ordering::SeqCst);
                moqui_ml::hardware::memory_less_mapped(bytes)
            }),
            ..EngineHooks::default()
        },
    );
    let started = Instant::now();
    let session = engine.open(&spec, "test", json!({})).expect("open");
    let Ok(Response::Info(info)) = session.call(Request::Info) else {
        panic!("info")
    };
    println!("loaded in {:?}: {info}", started.elapsed());
    let _ = engine.host_memory();
    let held = mapped.load(std::sync::atomic::Ordering::SeqCst);
    println!(
        "mapped, as admission counts it: {:.2} GiB",
        held as f64 / (1u64 << 30) as f64
    );
    // experts the plan left in RAM are counted held (mapped from the body); a plan with none there maps nothing
    let plan = info["plan"].as_str().unwrap_or("");
    let in_ram = plan.contains(" layers on the CPU") && !plan.contains("(0 layers on the CPU");
    if cfg!(unix) {
        if in_ram {
            assert!(
                held > 1 << 30,
                "the experts left in RAM are counted held: {held}; {plan}"
            );
        } else {
            assert_eq!(held, 0, "{plan}");
        }
    }
    assert_eq!(info["context"], context);
    assert_eq!(info["tool_format"], "qwen_xml");

    let generate = |messages: Value, options: Value| -> (String, Value) {
        let started = Instant::now();
        let mut pieces = String::new();
        for event in session.send(Request::Generate {
            messages,
            options,
            images: Vec::new(),
        }) {
            match event {
                Event::Chunk(Chunk::Token { token }) => pieces.push_str(token.as_str().expect("a text piece")),
                Event::Chunk(other) => panic!("a chunk {other:?}"),
                Event::Done(Ok(Response::Generated { result, .. })) => {
                    assert_eq!(
                        pieces,
                        result["text"].as_str().unwrap(),
                        "the streamed pieces are the text"
                    );
                    let output = result["usage"]["output"].as_f64().unwrap();
                    let decode = result["timings"]["decode_ms"].as_f64().unwrap().max(1.0);
                    println!(
                        "{:?}: {} tok/s decoding; usage {}, timings {}, mtp {}\n  {:?}",
                        started.elapsed(),
                        (output * 1000.0 / decode).round(),
                        result["usage"],
                        result["timings"],
                        result["mtp"],
                        result["text"].as_str().unwrap()
                    );
                    return (pieces, result);
                }
                Event::Done(other) => panic!("generate: {other:?}"),
            }
        }
        panic!("no response")
    };
    let user = |text: &str| json!({"role": "user", "content": text});

    // Two greedy turns of one conversation, the second going on from the first's context.
    let mut messages = vec![user("What is the capital of France? Answer in one word.")];
    let greedy = json!({"temperature": 0, "max_tokens": 32, "cache": "capitals"});
    let (text, first) = generate(Value::Array(messages.clone()), greedy.clone());
    assert!(text.contains("Paris"), "{first}");
    assert_eq!(first["finish"], "stop", "{first}");
    messages.push(json!({"role": "assistant", "content": text}));
    messages.push(user("And of Italy? One word."));
    let (rome, second) = generate(Value::Array(messages.clone()), greedy.clone());
    assert!(rome.contains("Rome"), "{second}");
    let cached = second["usage"]["cached"].as_u64().unwrap();
    assert!(cached >= first["usage"]["input"].as_u64().unwrap(), "{second}");

    // A tool call: the arguments held to the tool's parameters.
    let tools = json!([{"type": "function", "function": {"name": "get_weather", "description": "The weather now",
        "parameters": {"type": "object", "properties": {"city": {"type": "string"},
            "unit": {"type": "string", "enum": ["celsius", "fahrenheit"]}}, "required": ["city", "unit"]}}}]);
    let (text, call) = generate(
        json!([user("What is the weather in Paris, in celsius? Use the tool.")]),
        json!({"temperature": 0, "max_tokens": 200, "tools": tools, "cache": "tools"}),
    );
    // Qwen's XML in the tags, as its template writes calls (no grammar holds it)
    let inner = text
        .split("<tool_call>")
        .nth(1)
        .and_then(|rest| rest.split("</tool_call>").next())
        .unwrap_or_else(|| panic!("no tool call: {call}"));
    assert!(inner.contains("<function=get_weather>"), "{inner:?}");
    assert!(inner.contains("<parameter=unit>\ncelsius\n</parameter>"), "{inner:?}");
    assert!(inner.contains("<parameter=city>\nParis\n</parameter>"), "{inner:?}");

    // The first conversation again: the tool call's parked it, and its next turn resumes it.
    assert!(call["timings"]["park_ms"].is_number(), "{call}");
    messages.push(json!({"role": "assistant", "content": rome}));
    messages.push(user("And of Spain? One word."));
    let (text, third) = generate(Value::Array(messages.clone()), greedy);
    assert!(text.contains("Madrid"), "{third}");
    assert!(third["timings"]["resume_ms"].is_number(), "{third}");
    assert!(
        third["usage"]["cached"].as_u64().unwrap() >= second["usage"]["input"].as_u64().unwrap(),
        "{third}"
    );
    let Ok(Response::Info(info)) = session.call(Request::Info) else {
        panic!("info")
    };
    println!("caches {}", info["caches"]);
    assert_eq!(info["caches"]["conversations"], 2, "{info}");
    assert_eq!(info["caches"]["parked"], 1, "{info}");

    // Conversations of one scope that start with the same system message and tools (Assist's prompt, made as long with its
    // tools as one of its conversations starts with): the second runs its own part alone, to the same reply.
    let core = std::fs::read_to_string(prompt_dir.join("core.md")).expect("core.md");
    let facts: String = (0..160)
        .map(|n| {
            format!(
                "- Shelf {n} of the stock room holds bin {} and is counted on day {}.\n",
                n * 7 + 3,
                n % 28 + 1
            )
        })
        .collect();
    let opened = |question: &str| json!([{"role": "system", "content": format!("{core}\n\n{facts}")}, user(question)]);
    let options = |more: Value| {
        let mut options = json!({"temperature": 0, "max_tokens": 48, "tools": tools});
        options
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        options
    };
    let (_, one) = generate(
        opened("On what day is shelf 11 counted? Answer from your instructions in one short sentence."),
        options(json!({"cache": "opening-1", "cache_prefix": "ann"})),
    );
    assert_eq!(one["usage"]["cached"], 0, "{one}");
    assert!(one["timings"]["prefix_ms"].is_number(), "{one}");
    let question = opened("Which bin does shelf 42 hold? Answer from your instructions in one short sentence.");
    let (shared, two) = generate(
        question.clone(),
        options(json!({"cache": "opening-2", "cache_prefix": "ann"})),
    );
    let (input, cached) = (
        two["usage"]["input"].as_u64().unwrap(),
        two["usage"]["cached"].as_u64().unwrap(),
    );
    assert!(cached > 4000 && cached < input && input - cached < 100, "{two}");
    let (alone, whole) = generate(question, options(json!({})));
    assert_eq!(whole["usage"]["cached"], 0, "{whole}");
    assert_eq!(shared, alone, "the reply of a run without the shared opening");
    assert!(shared.contains("297"), "{shared}");
    let first = |result: &Value| result["timings"]["first_token_ms"].as_f64().unwrap();
    assert!(first(&two) * 3.0 < first(&whole), "{two} {whole}");

    // Sampled at the model card's settings, the block drafting.
    let (_, sampled) = generate(
        json!([user("Write a short paragraph about the sea.")]),
        json!({"seed": 7, "max_tokens": 200}),
    );
    assert!(sampled["mtp"]["accepted"].as_u64().unwrap() > 0, "{sampled}");
    // The presence penalty's part in the drafts' acceptance (the card's 1.5 without thinking).
    let (_, unpenalized) = generate(
        json!([user("Write a short paragraph about the sea.")]),
        json!({"seed": 7, "max_tokens": 200, "presence_penalty": 0}),
    );
    assert!(unpenalized["mtp"]["accepted"].as_u64().unwrap() > 0, "{unpenalized}");

    // Thinking.
    let (_, thought) = generate(
        json!([user("Is 221 a prime number?")]),
        json!({"enable_thinking": true, "max_tokens": 600, "seed": 1}),
    );
    assert!(thought["usage"]["reasoning"].as_u64().unwrap() > 0, "{thought}");
}

/// `model.step(contexts, options)` from a model script: two contexts stepped together, greedy with drafts, their first
/// tokens llama.cpp's; one options object for both, or one each; a context given twice refused.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB) and a GPU"]
fn steps_from_a_script_on_gpu() {
    use moqui_ml::session::{Engine, EngineConfig, EngineHooks, Event, Mode, ModelSpec, Request, Response};
    use moqui_ml::store::need::Need;
    use serde_json::{json, Value};

    let scratch = std::env::temp_dir().join(format!("qwen4-steps-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    let script = scratch.join("steps.js");
    let prompts = json!([references()[0].prompt, references()[1].prompt]);
    std::fs::write(
        &script,
        format!(
            r#";(() => {{
function load(weights, conf) {{
    const names = Object.keys(weights.files)
    const file = re => weights.files[names.find(n => re.test(n))]
    return {{q: new ec.ml.Qwen4(file(/-00001-of-00002\.gguf$/), file(/-00002-of-00002\.gguf$|-ngram-/), {{context: 4096, contexts: 2}})}}
}}
function info(model) {{
    return {{context: 4096, contexts: model.q.contexts}}
}}
function generate(model, messages, opts, onToken) {{
    const q = model.q
    const prompts = {prompts}
    const run = each => {{
        const cs = prompts.map((p, i) => {{
            const c = q.context({{seed: i}})
            c.prefill(p)
            return c
        }})
        const outs = cs.map(() => [])
        while (outs.some(o => o.length < 16)) {{
            const got = q.step(cs, each ? [{{temperature: 0, drafts: 2}}, {{temperature: 0, drafts: 1}}] : {{temperature: 0, drafts: 2}})
            got.forEach((ids, i) => outs[i].push(...ids))
        }}
        return {{outs, stats: cs.map(c => c.stats)}}
    }}
    const one = run(false)
    const each = run(true)
    let twice = null
    const c = q.context()
    c.prefill(prompts[0])
    try {{
        q.step([c, c], {{temperature: 0}})
    }} catch (e) {{
        twice = String(e)
    }}
    const text = JSON.stringify({{one, each, twice}})
    return {{text, finish: "stop", usage: {{input: 0, cached: 0, output: 0, reasoning: 0}}, timings: {{}}}}
}}
function reset(model) {{
    return model
}}
return {{load, info, generate, reset}}
}})()
"#
        ),
    )
    .unwrap();
    let (model_dir, files) = model_files();
    let spec = ModelSpec {
        id: "qwen4-steps".to_string(),
        mode: Mode::Chat,
        script,
        script_sha256: None,
        settings: with_engram(json!({"places_itself": true}), &files),
        dir: model_dir,
        files,
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: Need {
            weights_bytes: 0,
            working_bytes: 8 << 30,
            exact: true,
        },
        dtype: None,
        device: None,
        lib_roots: Vec::new(),
    };
    let engine = Engine::new(
        EngineConfig {
            max_concurrent: 1,
            device: gpu_kind(),
            call_timeout: std::time::Duration::from_secs(600),
            ..EngineConfig::default()
        },
        EngineHooks::default(),
    );
    let session = engine.open(&spec, "test", json!({})).expect("open");
    let Ok(Response::Info(info)) = session.call(Request::Info) else {
        panic!("info")
    };
    assert_eq!(info["contexts"], 2, "{info}");
    let mut text = None;
    for event in session.send(Request::Generate {
        messages: json!([]),
        options: json!({}),
        images: Vec::new(),
    }) {
        match event {
            Event::Done(Ok(Response::Generated { result, .. })) => text = result["text"].as_str().map(String::from),
            Event::Done(other) => panic!("generate: {other:?}"),
            Event::Chunk(_) => {}
        }
    }
    let got: Value = serde_json::from_str(&text.expect("a result")).unwrap();
    println!("{got}");
    for run in ["one", "each"] {
        for (i, r) in references().iter().enumerate() {
            let ids: Vec<u32> = got[run]["outs"][i]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap() as u32)
                .collect();
            // up to France's near tie at its fifth token
            assert_eq!(ids[..4], r.generated[..4], "{run}: {}", r.name);
        }
    }
    assert!(
        got["each"]["stats"][1]["drafted"].as_u64().unwrap() < got["each"]["stats"][0]["drafted"].as_u64().unwrap()
    );
    assert!(got["twice"].as_str().unwrap_or("").contains("twice"), "{got}");
    let _ = std::fs::remove_dir_all(&scratch);
}

/// Several callers on one loaded model (the catalog's `batches`, plans/archive/Qwen4-Local.md S4): `MOQUI_QWEN4_BATCH` (4)
/// sessions of `ml/qwen4.js` share it, their replies stepped together, against the same replies one after another on
/// one session; each reply on topic, the tokens a second over all of them shown.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB) and a GPU"]
fn serves_sessions_together_on_gpu() {
    use moqui_ml::session::{Engine, EngineConfig, EngineHooks, Mode, ModelSpec, Request, Response};
    use moqui_ml::store::need::Need;
    use serde_json::{json, Value};
    use std::time::{Duration, Instant};

    let b: usize = std::env::var("MOQUI_QWEN4_BATCH")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    let ml_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml");
    let (model_dir, files) = model_files();
    let spec = ModelSpec {
        id: "qwen4-35b-a3b".to_string(),
        mode: Mode::Chat,
        script: ml_dir.join("qwen4.js"),
        script_sha256: None,
        settings: with_engram(
            json!({"places_itself": true, "max_tokens": 8192, "batches": true, "contexts": b, "mtp_drafts": 2}),
            &files,
        ),
        dir: model_dir,
        files,
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: Need {
            weights_bytes: 0,
            working_bytes: 8 << 30,
            exact: true,
        },
        dtype: None,
        device: None,
        lib_roots: vec![ml_dir],
    };
    let engine = Engine::new(
        EngineConfig {
            max_concurrent: 1,
            device: gpu_kind(),
            call_timeout: Duration::from_secs(600),
            ..EngineConfig::default()
        },
        EngineHooks::default(),
    );
    let topics = [
        ("the sea", "sea"),
        ("mountains", "mountain"),
        ("a library", "librar"),
        ("bread", "bread"),
        ("the moon", "moon"),
        ("a garden", "garden"),
        ("trains", "train"),
        ("rain", "rain"),
    ];
    let ask = |i: usize| Request::Generate {
        messages: json!([{"role": "user", "content": format!("Write a paragraph about {}.", topics[i % 8].0)}]),
        options: json!({"temperature": 0, "max_tokens": 160, "cache": format!("topic-{i}")}),
        images: Vec::new(),
    };
    let reply = |r: Result<Response, _>| -> Value {
        match r {
            Ok(Response::Generated { result, .. }) => result,
            other => panic!("generate: {other:?}"),
        }
    };
    let sessions: Vec<_> = (0..b)
        .map(|i| engine.open(&spec, &format!("caller-{i}"), json!({})).expect("opens"))
        .collect();
    assert_eq!(engine.loaded().len(), 1, "one model for all the sessions");
    // warm
    reply(sessions[0].call(ask(0)));
    let started = Instant::now();
    let mut alone = 0;
    for i in 0..b {
        alone += reply(sessions[0].call(ask(i)))["usage"]["output"].as_u64().unwrap();
    }
    let alone_s = started.elapsed().as_secs_f32();
    let started = Instant::now();
    let results: Vec<Value> = std::thread::scope(|s| {
        let handles: Vec<_> = sessions
            .iter()
            .enumerate()
            .map(|(i, session)| s.spawn(move || reply(session.call(ask(i)))))
            .collect();
        handles.into_iter().map(|h| h.join().expect("a caller")).collect()
    });
    let together_s = started.elapsed().as_secs_f32();
    let together: u64 = results.iter().map(|r| r["usage"]["output"].as_u64().unwrap()).sum();
    for (i, r) in results.iter().enumerate() {
        let text = r["text"].as_str().unwrap().to_lowercase();
        assert!(text.contains(topics[i % 8].1), "{i}: {text}");
    }
    let Ok(Response::Info(info)) = sessions[0].call(Request::Info) else {
        panic!("info")
    };
    println!(
        "{b} replies one after another {:.1} tok/s in all, together {:.1}; caches {}",
        alone as f32 / alone_s,
        together as f32 / together_s,
        info["caches"]
    );
}

/// A long prompt beside a reply through the session engine (plans/archive/Qwen4-Local.md §6, "A long prompt holds up the
/// others' replies"): two sessions of `ml/qwen4.js` share the model. While one streams a reply, the other sends a
/// message of about `MOQUI_QWEN4_LONG_PROMPT` tokens (32768: `testdata/qwen4/long_12000.json`'s text over and over) and
/// a question: the reply's pieces keep coming while that prompt runs (the longest wait between them under a second).
/// Then the long message again, stopped in its prompt: it ends there with no output, well before its prompt would.
/// Shows the long prompt's time alone first.
#[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB) and a GPU"]
fn long_prompt_beside_a_reply_on_gpu() {
    use moqui_ml::session::{Chunk, Engine, EngineConfig, EngineHooks, Event, Mode, ModelSpec, Request, Response};
    use moqui_ml::store::need::Need;
    use serde_json::{json, Value};
    use std::time::{Duration, Instant};

    let len = env("MOQUI_QWEN4_LONG_PROMPT", 32768);
    let text = {
        let mut file = std::fs::File::open(body()).unwrap();
        let meta: std::collections::BTreeMap<_, _> = Content::read(&mut file).unwrap().metadata.into_iter().collect();
        let tokenizer = moqui_ml::tokenizer::Tokenizer::from_gguf(&meta).unwrap();
        let ids: Vec<u32> = prompt_of(&long_reference(12000))
            .into_iter()
            .cycle()
            .take(len)
            .collect();
        tokenizer.decode(&ids, true).unwrap()
    };
    let ml_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml");
    let (model_dir, files) = model_files();
    let spec = ModelSpec {
        id: "qwen4-35b-a3b".to_string(),
        mode: Mode::Chat,
        script: ml_dir.join("qwen4.js"),
        script_sha256: None,
        settings: with_engram(
            json!({"places_itself": true, "max_tokens": len + 4096, "batches": true, "contexts": 2,
                "mtp_drafts": 2, "kv_cache": std::env::var("MOQUI_QWEN4_KV").unwrap_or_else(|_| "auto".to_string())}),
            &files,
        ),
        dir: model_dir,
        files,
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: Need {
            weights_bytes: 0,
            working_bytes: 8 << 30,
            exact: true,
        },
        dtype: None,
        device: None,
        lib_roots: vec![ml_dir],
    };
    let engine = Engine::new(
        EngineConfig {
            max_concurrent: 1,
            device: gpu_kind(),
            call_timeout: Duration::from_secs(600),
            ..EngineConfig::default()
        },
        EngineHooks::default(),
    );
    let ask = |content: String, max_tokens: usize, cache: Option<&str>| Request::Generate {
        messages: json!([{"role": "user", "content": content}]),
        options: json!({"temperature": 0, "max_tokens": max_tokens, "cache": cache}),
        images: Vec::new(),
    };
    let long_ask = || {
        ask(
            format!("{text}\n\nWhat is the text above about? One sentence."),
            32,
            Some("long"),
        )
    };
    let result_of = |r: Result<Response, _>| -> (Value, bool) {
        match r {
            Ok(Response::Generated { result, stopped, .. }) => (result, stopped),
            other => panic!("generate: {other:?}"),
        }
    };
    let a = engine.open(&spec, "replying", json!({})).expect("opens");
    let b = engine.open(&spec, "prompting", json!({})).expect("joins");
    // warm
    result_of(a.call(ask("Say hello.".to_string(), 8, None)));
    let (alone, _) = result_of(b.call(ask(format!("{text}\n\nWhat is the text above about?"), 1, None)));
    println!(
        "a prompt of {} tokens alone: {} ms",
        alone["usage"]["input"], alone["timings"]["prefill_ms"]
    );
    let counting = || {
        ask(
            "Count from 1 to 3000, one number a line, nothing else.".to_string(),
            3000,
            Some("count"),
        )
    };
    let (times, prompt, asked, answered, stop_s, stopped) = std::thread::scope(|s| {
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let replying = s.spawn(move || {
            let mut times = Vec::new();
            let mut done = None;
            for event in a.send(counting()) {
                match event {
                    Event::Chunk(Chunk::Token { .. }) => {
                        if times.is_empty() {
                            let _ = started_tx.send(());
                        }
                        times.push(Instant::now());
                    }
                    Event::Chunk(other) => panic!("a chunk {other:?}"),
                    Event::Done(r) => done = Some(result_of(r).0),
                }
            }
            (times, done.expect("an answer"))
        });
        started_rx.recv().expect("the reply started");
        std::thread::sleep(Duration::from_millis(500));
        let asked = Instant::now();
        let (prompt, _) = result_of(b.call(long_ask()));
        let answered = Instant::now();
        // again without its kept conversation, stopped in its prompt
        let started = Instant::now();
        let pending = b.send(ask(format!("{text}\n\nAnd now in two sentences?"), 32, None));
        std::thread::sleep(Duration::from_secs(1));
        pending.stop();
        let stopped = result_of(pending.wait());
        let stop_s = started.elapsed().as_secs_f32();
        let (times, _) = replying.join().expect("the reply");
        (times, prompt, asked, answered, stop_s, stopped)
    });
    let during: Vec<Instant> = times.iter().copied().filter(|&t| t >= asked && t <= answered).collect();
    let before = times
        .iter()
        .copied()
        .rfind(|&t| t < asked)
        .expect("pieces before the prompt");
    let longest = std::iter::once(before)
        .chain(during.iter().copied())
        .collect::<Vec<_>>()
        .windows(2)
        .map(|w| (w[1] - w[0]).as_secs_f32())
        .fold(0f32, f32::max);
    let prompt_s = (answered - asked).as_secs_f32();
    println!(
        "a prompt of {} tokens beside a reply: answered in {prompt_s:.2}s (its prompt {} ms): {}",
        prompt["usage"]["input"], prompt["timings"]["prefill_ms"], prompt["text"]
    );
    println!(
        "the reply meanwhile: {} pieces ({:.1} a second), its longest wait {:.0} ms; {} pieces in all, the last {:.1}s after the answer",
        during.len(),
        during.len() as f32 / prompt_s,
        longest * 1000.0,
        times.len(),
        times.last().map_or(0.0, |&t| t.saturating_duration_since(answered).as_secs_f32())
    );
    println!("stopped in its prompt after {stop_s:.2}s: {}", stopped.0);
    assert!(
        times.last().is_some_and(|&t| t > answered),
        "the reply went on past the prompt"
    );
    assert!(longest < 1.0, "the reply waited {longest:.2}s for a piece");
    assert!(prompt["usage"]["output"].as_u64().unwrap() > 0, "{prompt}");
    assert!(stopped.1, "stopped");
    assert_eq!(
        (&stopped.0["finish"], &stopped.0["usage"]["output"]),
        (&json!("stop"), &json!(0)),
        "{}",
        stopped.0
    );
    assert!(
        stop_s < prompt_s / 2.0,
        "stopped in {stop_s:.2}s, its prompt about {prompt_s:.2}s"
    );
}

/// The body's tokenizer (pre-tokenizer `qwen4`) encodes as llama.cpp does (`testdata/qwen4/tokens.json`): punctuation,
/// numbers, accents, scripts with combining marks, CJK, code's whitespace, emoji, the chat tokens; a decomposed accent
/// as Qwen's NFC normalization makes it, which llama.cpp skips.
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB)"]
fn tokenizes_as_llama_cpp() {
    let mut file = std::fs::File::open(body()).unwrap();
    let content = Content::read(&mut file).unwrap();
    let meta: std::collections::BTreeMap<_, _> = content.metadata.into_iter().collect();
    let tokenizer = moqui_ml::tokenizer::Tokenizer::from_gguf(&meta).unwrap();
    let data: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/qwen4/tokens.json")).unwrap(),
    )
    .unwrap();
    for case in data["cases"].as_array().unwrap() {
        let text = case["text"].as_str().unwrap();
        let mut expected: Vec<u32> = case["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap() as u32)
            .collect();
        let mut decoded = text.to_string();
        if text.contains("e\u{301}") {
            // The Qwen tokenizers normalize to NFC first (Qwen3.5's tokenizer.json); llama.cpp does not, so its " e"
            // and U+0301 are one " é" here.
            let at = expected
                .windows(2)
                .position(|w| w == [378, 52033])
                .expect("llama.cpp's ' e' and U+0301");
            expected.splice(at..at + 2, [3825]);
            decoded = text.replace("e\u{301}", "\u{e9}");
        }
        let ids = tokenizer.encode_with(text, false, false).unwrap();
        assert_eq!(ids, expected, "{text:?}");
        assert_eq!(
            tokenizer.decode(&ids, false).unwrap(),
            decoded,
            "the decoding of {text:?}"
        );
    }
}

/// Compare against the same weights, devices and chunk boundaries, with a blocking
/// serial forward per chunk. MOQUI_QWEN4_LONG selects the 3,000 or 12,000 token fixture.
/// MOQUI_QWEN4_MTP also checks draft acceptance after the pipelined prefix.
#[cfg(feature = "vulkan")]
#[test]
#[ignore = "needs the Qwen4 GGUFs, two Vulkan devices and MOQUI_QWEN4_SPLIT"]
fn pipelined_prompt_on_gpu() {
    let placement = placed(0, false);
    let mut model = Qwen4::load_on(&body(), Some(&engram()), &placement).unwrap();
    model.prefill_chunk = 512;
    assert!(model.device.is_vulkan());
    assert!(!model.layers[0].device.same_device(&model.device));
    assert!(model.layers.last().unwrap().device.same_device(&model.device));
    let ids = prompt_of(&long_reference(env("MOQUI_QWEN4_LONG", 3000)));
    let width = model.prefill_chunk;
    let len = ids.len();
    let run = |serial: bool| {
        let mut state = model.state(len + 32).unwrap();
        let start = std::time::Instant::now();
        let logits = if serial {
            let mut last = None;
            for piece in ids.chunks(width) {
                last = Some(model.forward_hidden(piece, &[], &mut state).unwrap().1);
            }
            last.unwrap().squeeze(0).unwrap().to_vec1::<f32>().unwrap()
        } else {
            model.forward(&ids, &mut state).unwrap()
        };
        println!(
            "prompt {len} serial={serial} {:.1} tok/s",
            len as f64 / start.elapsed().as_secs_f64()
        );
        assert_eq!(state.len, len);
        assert!(logits.iter().all(|x| x.is_finite()));
        let next = model.forward(&[ids[0]], &mut state).unwrap();
        (logits, next)
    };
    let compare = |actual: &[f32], expected: &[f32]| {
        assert_eq!(actual.len(), expected.len());
        assert_eq!(
            actual
                .iter()
                .zip(expected)
                .position(|(a, b)| a.to_bits() != b.to_bits()),
            None
        );
    };
    let (expected, next) = run(true);
    for _ in 0..env("MOQUI_QWEN4_REPEATS", 1) {
        let (got, decoded) = run(false);
        compare(&got, &expected);
        compare(&decoded, &next);
    }
    // Keep a prefix, accept a pending token, then run through several groups and
    // a short tail. Restoring the prefix must also restore its n-gram history.
    let mut ctx = model.context(len + 32, 7).unwrap();
    ctx.prefill(&model, &ids[..width]).unwrap();
    let prefix = ctx.snapshot().unwrap();
    ctx.accept(&model, ids[width]).unwrap();
    ctx.prefill(&model, &ids[width + 1..]).unwrap();
    assert_eq!(ctx.tokens(), ids);
    compare(&ctx.logits(&model).unwrap(), &expected);
    let mut restored = prefix;
    restored.prefill(&model, &ids[width..]).unwrap();
    compare(&restored.logits(&model).unwrap(), &expected);

    if placement.mtp {
        let greedy = moqui_ml::ops::SampleOptions {
            temperature: 0.0,
            ..Default::default()
        };
        let decode = |mut c: moqui_ml::ops::qwen4::Context| {
            let mut out = Vec::new();
            for _ in 0..10 {
                out.push(c.step(&model, &greedy, 2).unwrap());
            }
            (out, c.stats().accepted)
        };
        let piped = decode(restored);
        let mut serial = model.context(len + 32, 7).unwrap();
        for piece in ids.chunks(width) {
            serial.prefill(&model, piece).unwrap();
        }
        assert_eq!(piped, decode(serial));
    }

    // A producer error must reach the caller even after a successful handoff.
    let mut broken = ids[..width * 2].to_vec();
    broken[width] = u32::MAX;
    let mut state = model.state(len).unwrap();
    let _ = model.forward_checked(&ids[..2], &mut state).unwrap();
    assert!(model.forward(&broken, &mut state).is_err());
    assert!(model.rollback(&mut state, 1).is_err());
    assert!(model.forward(&ids[..1], &mut state).is_err());

    // A suffix error must unblock the worker even if it is sending another chunk.
    let mut state = model.state(len).unwrap();
    let Some(moqui_ml::ops::qwen4::model::MixerState::Full(last)) = state.mixers.last_mut() else {
        panic!("expected a full attention layer on the primary");
    };
    last.len = len;
    let error = model.forward(&ids, &mut state).unwrap_err();
    assert!(error.to_string().contains("fill the context"), "{error}");
    assert!(state.mixers.is_empty());
}

/// Compare MTP on the same long prompt with serial and overlapping prefill.
/// Time decode after the first token, with the draft block resident in all cases.
/// A warm-up per shape excludes first-use Vulkan compilation from the medians.
#[cfg(feature = "vulkan")]
#[test]
#[ignore = "needs the Qwen4 GGUFs, two Vulkan devices and MOQUI_QWEN4_SPLIT"]
fn pipelined_mtp_on_gpu() {
    use std::time::Instant;

    let placement = placed(0, true);
    let mut model = Qwen4::load_on(&body(), Some(&engram()), &placement).unwrap();
    model.prefill_chunk = 512;
    assert!(model.device.is_vulkan() && !model.layers[0].device.same_device(&model.device));
    assert!(model.layers.last().unwrap().device.same_device(&model.device));
    let ids = prompt_of(&long_reference(env("MOQUI_QWEN4_LONG", 3000)));
    let count = env("MOQUI_QWEN4_TOKENS", 96);
    let runs = env("MOQUI_QWEN4_REPEATS", 3);
    assert!(count > 1 && runs > 0);
    let opts = moqui_ml::ops::SampleOptions {
        temperature: 0.0,
        ..Default::default()
    };
    let mut reference = None;
    let mut plain = Vec::new();
    let mut serial_two = None;
    for (serial, drafts) in [(false, 0), (false, 1), (true, 2), (false, 2), (false, 3)] {
        let mut prompt = Vec::new();
        let mut decode = Vec::new();
        let mut samples = None;
        for run in 0..=runs {
            let mut ctx = model.context((ids.len() + count + 32).max(4096), 7).unwrap();
            placement.device.synchronize().unwrap();
            model.layers[0].device.synchronize().unwrap();
            let start = Instant::now();
            let width = if serial { model.prefill_chunk } else { ids.len() };
            for piece in ids.chunks(width) {
                ctx.prefill(&model, piece).unwrap();
            }
            let logits = ctx.logits(&model).unwrap();
            let pp = ids.len() as f64 / start.elapsed().as_secs_f64();
            assert!(logits.iter().all(|x| x.is_finite()));
            assert_eq!(logits, *reference.get_or_insert_with(|| logits.clone()));
            let mut out = ctx.step(&model, &opts, 0).unwrap();
            let start = Instant::now();
            while out.len() < count {
                let want = drafts.min(count - out.len() - 1);
                out.extend(ctx.step(&model, &opts, want).unwrap());
            }
            let tg = (count - 1) as f64 / start.elapsed().as_secs_f64();
            let stats = ctx.stats();
            let sample = (out, stats.steps, stats.accepted, stats.drafted);
            assert_eq!(sample, *samples.get_or_insert_with(|| sample.clone()));
            if run > 0 {
                prompt.push(pp);
                decode.push(tg);
            }
        }
        let sample = samples.unwrap();
        if drafts == 0 {
            plain.clone_from(&sample.0);
        } else if drafts == 2 {
            assert_eq!(sample, *serial_two.get_or_insert_with(|| sample.clone()));
        }
        let common = sample.0.iter().zip(&plain).take_while(|(a, b)| a == b).count();
        let median = |mut rates: Vec<f64>| {
            rates.sort_by(f64::total_cmp);
            (rates[(runs - 1) / 2] + rates[runs / 2]) / 2.
        };
        println!(
            "serial={serial} drafts={drafts} prompt {:.1} decode {:.1} tok/s, accepted {}/{}, common prefix {common}/{count}",
            median(prompt), median(decode), sample.2, sample.3
        );
    }
}
