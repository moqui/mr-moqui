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

//! Regression checks for Glimmer's rolling cache, plus opt-in checks with Meta and DASLab GGUFs (GL1).
use super::*;

#[test]
fn rejection_at_window_rollover_restores_every_previous_key() {
    let mut c = Cache::new(&Device::Cpu, 1, 2, 64, Some(4), 16).unwrap();
    let rows = |start: usize, n: usize| {
        let v: Vec<f32> = (start..start + n).flat_map(|i| [i as f32, 0.0]).collect();
        Tensor::from_vec(v, (n, 1, 2), &Device::Cpu).unwrap()
    };
    assert_eq!(
        c.selection(2, 3).unwrap().unwrap().to_vec2::<u32>().unwrap(),
        [[0, 1, 2, u32::MAX], [0, 1, 2, 3], [1, 2, 3, 4]]
    );
    for (at, n) in [(0, 4), (4, 16), (20, 16), (20, 2), (22, 3)] {
        let r = rows(at, n);
        let offset = c.write(at, &r, &r).unwrap();
        if at == 20 {
            assert_eq!(offset, 4);
            let past = c.kv.get(0).unwrap().get(0).unwrap().narrow(0, 0, 4).unwrap();
            assert_eq!(
                past.to_vec2::<f32>().unwrap(),
                rows(16, 4).squeeze(1).unwrap().to_vec2::<f32>().unwrap()
            );
            assert_eq!(
                c.selection(offset, n)
                    .unwrap()
                    .unwrap()
                    .get(0)
                    .unwrap()
                    .to_vec1::<u32>()
                    .unwrap(),
                [1, 2, 3, 4]
            );
        }
        if at == 22 {
            assert_eq!(
                c.selection(offset, n)
                    .unwrap()
                    .unwrap()
                    .get(0)
                    .unwrap()
                    .to_vec1::<u32>()
                    .unwrap(),
                [3, 4, 5, 6]
            );
        }
    }
}

#[test]
#[ignore = "acceptance: the Meta or DASLab Glimmer target, GLIMMER_GGUF and optional GLIMMER_DEVICE"]
fn real_glimmer() {
    let path = std::env::var("GLIMMER_GGUF").unwrap();
    let mut cfg = Config {
        global_cache: if std::env::var_os("GLIMMER_FP8").is_some() {
            GlobalCache::Fp8
        } else if std::env::var_os("GLIMMER_INT4").is_some() {
            GlobalCache::Int4
        } else {
            GlobalCache::Native
        },
        ..Default::default()
    };
    if let Ok(name) = std::env::var("GLIMMER_DEVICE") {
        let dev = crate::device::device(crate::device::DeviceKind::parse(&name).unwrap()).unwrap();
        cfg.device = dev.as_candle().unwrap().clone();
        if let Some(second) = crate::device::other_gpus(&dev).first() {
            cfg.second = Some((second.as_candle().unwrap().clone(), 20));
        }
    }
    let model = Glimmer::load(Path::new(&path), cfg).unwrap();
    let draft = std::env::var("GLIMMER_DRAFT").ok();
    let model = if let Some(file) = &draft {
        model.with_draft(Path::new(file)).unwrap()
    } else {
        model
    };
    let tok = crate::tokenizer::Tokenizer::from_gguf(&model.metadata).unwrap();
    let input = std::env::var("GLIMMER_INPUT").unwrap_or_else(|_| "The capital of France is".into());
    let ids = tok.encode(&input, true).unwrap();
    eprintln!("prompt {} {:?}", ids.len(), &ids[..ids.len().min(16)]);
    let mut ctx = model.context().unwrap();
    let start = std::time::Instant::now();
    let mut logits = None;
    for chunk in ids.chunks(512) {
        logits = Some(model.forward(&mut ctx, chunk, false).unwrap());
    }
    let mut logits = logits.unwrap();
    eprintln!("prefill {:?}", start.elapsed());
    let start = std::time::Instant::now();
    let mut output = vec![];
    let mut scores = vec![];
    let compare = std::env::var_os("GLIMMER_VERIFY_WIDTHS").is_some();
    let mut solo = vec![];
    for _ in 0..8 {
        let vals = logits.get(0).unwrap().to_vec1::<f32>().unwrap();
        let (id, value) = vals.iter().enumerate().max_by(|(_, x), (_, y)| x.total_cmp(y)).unwrap();
        assert!(value.is_finite());
        eprintln!("token {id} logit {value}");
        scores.push(*value);
        output.push(id as u32);
        if compare {
            solo.push(vals);
        }
        logits = model.forward(&mut ctx, &[id as u32], false).unwrap();
    }
    eprintln!("answer {:?}", tok.decode(&output, false).unwrap());
    eprintln!("decode {:?}", start.elapsed());
    if input == "The capital of France is" {
        assert_eq!(ids, [200000, 954, 7963, 323, 11698, 373]);
    }
    // llama.cpp 08c00f2, full prompt and eight single-token greedy steps. CPU except where noted.
    // The DASLab file gives a different completion on the short prompt.
    let daslab = path.ends_with("Muse-Glimmer-1.5-30B-GSQ-RCO-IQ3_XXS.gguf");
    let paris = [13796, 26, 589, 7963, 323, 11698, 373, 13796];
    let reference = if input == "The capital of France is" {
        if daslab {
            Some((
                [13796, 26, 589, 7963, 323, 26049, 373, 30827],
                [17.6172, 18.0341, 15.9265, 18.2084, 19.3195, 16.8574, 19.1834, 16.9632],
            ))
        } else {
            Some((
                paris,
                [17.8, 18.2741, 15.9765, 18.3388, 19.481, 17.0811, 19.4926, 18.6187],
            ))
        }
    } else if input == format!("{} The capital of France is", " A".repeat(2048)) {
        assert_eq!(ids.len(), 2054);
        Some((
            paris,
            if daslab && model.config.device.is_vulkan() {
                // llama.cpp Vulkan, 5070 Ti, all layers offloaded, ubatch 512. On this repeated
                // prompt the sixth winning logit is sensitive to precision across the window.
                [17.3189, 18.2451, 17.8232, 18.0336, 18.9759, 16.7729, 18.874, 17.5592]
            } else if daslab {
                [17.3463, 18.1959, 17.7206, 18.09, 18.9669, 16.9791, 18.8855, 17.5211]
            } else {
                [17.4817, 18.2746, 16.8207, 17.566, 19.1542, 17.5955, 19.1485, 17.0896]
            },
        ))
    } else {
        None
    };
    if let Some((tokens, reference)) = reference {
        assert_eq!(output, tokens);
        for (score, expected) in scores.iter().zip(reference) {
            assert!((score - expected).abs() < 0.25, "{score} vs {expected}");
        }
    }
    if compare {
        // Replay identical greedy inputs across the matrix-vector, matrix-matrix and
        // grouped-attention dispatch boundaries. Report the margin on both sides of a flip.
        for width in [8, 9, 15, 16] {
            let mut ctx = model.context().unwrap();
            for chunk in ids.chunks(512) {
                model.forward(&mut ctx, chunk, false).unwrap();
            }
            let mut tokens = output.clone();
            tokens.resize(width, output[0]);
            let batch = model
                .forward(&mut ctx, &tokens, true)
                .unwrap()
                .to_vec2::<f32>()
                .unwrap();
            for (i, row) in batch.iter().take(output.len() - 1).enumerate() {
                let (b, _) = row.iter().enumerate().max_by(|(_, x), (_, y)| x.total_cmp(y)).unwrap();
                let a = output[i + 1] as usize;
                if a != b {
                    eprintln!(
                        "width {width} token {} {a} vs {b}, single margin {}, batch margin {}",
                        i + 2,
                        solo[i + 1][a] - solo[i + 1][b],
                        row[a] - row[b]
                    );
                }
            }
        }
    }
    if draft.is_some() {
        let mut ctx = model.context().unwrap();
        for chunk in ids.chunks(512) {
            model.forward(&mut ctx, chunk, false).unwrap();
        }
        ctx.park().unwrap();
        model.resume(&mut ctx).unwrap();
        let mut got = vec![output[0]];
        let mut rng = crate::ops::Sampler::new(0);
        let opts = crate::ops::SampleOptions {
            temperature: 0.0,
            ..Default::default()
        };
        let limit = std::env::var("GLIMMER_DECODE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(output.len());
        let start = std::time::Instant::now();
        let mut steps = 0;
        while got.len() < limit {
            steps += 1;
            let more = model
                .step(&mut ctx, *got.last().unwrap(), 15, &opts, &got, &mut rng)
                .unwrap();
            eprintln!("verified {more:?}");
            got.extend_from_slice(&more);
        }
        eprintln!(
            "{} verified tokens in {steps} blocks in {:?}",
            got.len() - 1,
            start.elapsed()
        );
        assert_eq!(&got[..output.len()], &output);
    }
}

#[test]
fn int4_pages_commit_only_the_verified_rows_and_preserve_a_native_tail() {
    let mut c = Cache::compact(&Device::Cpu, 1, 32, 16).unwrap();
    let rows = |n: usize, v: f32| Tensor::full(v, (n, 1, 32), &Device::Cpu).unwrap();
    let write = |c: &mut Cache, at: usize, n: usize, v: f32| {
        assert_eq!(c.write(at, &rows(n, v), &rows(n, -v)).unwrap(), at);
    };
    write(&mut c, 0, 14, 1.0);
    write(&mut c, 14, 2, 2.0);
    // Reject one row. Only 15 rows may be compressed when the next call begins.
    write(&mut c, 15, 16, 3.0);
    write(&mut c, 17, 15, 4.0);
    let full = c.attention(32).unwrap();
    assert_eq!(full.dims(), [2, 1, 32, 32]);
    for (at, expected) in [(0, 1.), (13, 1.), (14, 2.), (15, 3.), (16, 3.), (17, 4.), (31, 4.)] {
        for side in 0..=1 {
            let got = full
                .get(side)
                .unwrap()
                .get(0)
                .unwrap()
                .get(at)
                .unwrap()
                .get(0)
                .unwrap()
                .to_scalar::<f32>()
                .unwrap();
            assert_eq!(got, if side == 0 { expected } else { -expected });
        }
    }
    assert_eq!(c.bytes(), 16 * 2 * 32 * 4 + 17 * 2 * 20);
}

#[test]
fn only_global_cache_scales_with_context() {
    use serde_json::json;
    let missing = Path::new("");
    let sizes = placement::Sizes::read(missing, Some(missing), Some(missing), &crate::tensor::Device::Cpu);
    let plan = |tokens: u64, kv: &str| {
        let conf = json!({"max_tokens":tokens,"contexts":2,"kv_cache":kv});
        let (_, report) = placement::plan(&conf, &crate::tensor::Device::Cpu, &[], &sizes).unwrap();
        assert_eq!(report.device_layers, 52);
        assert_eq!(report.contexts, 2);
        report.glimmer.unwrap().remove(0)
    };
    let small = plan(8192, "auto");
    let big = plan(131072, "auto");
    assert_eq!(small.window_kv, big.window_kv);
    assert_eq!(small.drafter, big.drafter);
    assert_eq!(big.global_kv, 16 * small.global_kv);
    let quantized = plan(131072, "int4");
    assert_eq!(big.window_kv, quantized.window_kv);
    assert!(quantized.global_kv < big.global_kv / 4);
    for bad in [
        json!({"contexts":0}),
        json!({"prefill_chunk":99999}),
        json!({"kv_cache":"unknown"}),
        json!({"kv_cache":"fp8"}),
    ] {
        assert!(placement::plan(&bad, &crate::tensor::Device::Cpu, &[], &sizes).is_err());
    }
}

#[test]
fn parking_copies_only_live_rows_and_restores_the_reserved_capacity() {
    let mut cache = Cache::new(&Device::Cpu, 1, 2, 2048, None, 16).unwrap();
    let row = Tensor::from_vec(vec![1f32, 2.], (1, 1, 2), &Device::Cpu).unwrap();
    let full = cache.bytes();
    cache.write(0, &row, &row).unwrap();
    cache.park(1).unwrap();
    assert_eq!(cache.bytes(), 16);
    cache.move_to(&Device::Cpu).unwrap();
    assert_eq!(cache.bytes(), full);
    cache.write(1, &row, &row).unwrap();
    assert_eq!(
        cache
            .kv
            .get(0)
            .unwrap()
            .get(0)
            .unwrap()
            .narrow(0, 0, 2)
            .unwrap()
            .to_vec2::<f32>()
            .unwrap(),
        [[1., 2.], [1., 2.]]
    );
}

#[test]
fn a_parked_prompt_survives_window_rollover_and_rejected_drafts() {
    let mut c = Cache::new(&Device::Cpu, 1, 32, 64, Some(4), 16).unwrap();
    let rows = |n: usize, v: f32| Tensor::full(v, (n, 1, 32), &Device::Cpu).unwrap();
    let initial = rows(20, 1.);
    c.write(0, &initial, &initial).unwrap();
    let mut copy = c.snapshot(20).unwrap();
    let updated = rows(16, 2.);
    c.write(20, &updated, &updated).unwrap();
    let retry = rows(2, 3.);
    c.write(21, &retry, &retry).unwrap();
    copy.move_to(&Device::Cpu).unwrap();
    assert!(copy
        .kv
        .flatten_all()
        .unwrap()
        .to_vec1::<f32>()
        .unwrap()
        .iter()
        .all(|x| *x == 1.));
    assert_eq!(copy.write(20, &retry, &retry).unwrap(), 4);
    assert_eq!(c.write(23, &retry, &retry).unwrap(), 7);
}

#[test]
fn batched_rotary_angles_match_individual_interleaved_heads() {
    let input = Tensor::arange(0u32, 3 * 4 * 64, &Device::Cpu)
        .unwrap()
        .to_dtype(DType::F32)
        .unwrap()
        .reshape((3, 4, 64))
        .unwrap();
    let angles = Tensor::arange(0u32, 3 * 32, &Device::Cpu)
        .unwrap()
        .to_dtype(DType::F32)
        .unwrap()
        .reshape((3, 32))
        .unwrap();
    let t = Turns {
        cos: angles.cos().unwrap(),
        sin: angles.sin().unwrap(),
    };
    let transposed = input
        .transpose(0, 1)
        .unwrap()
        .unsqueeze(0)
        .unwrap()
        .contiguous()
        .unwrap();
    let expected = candle_nn::rotary_emb::rope_i(&transposed, &t.cos, &t.sin)
        .unwrap()
        .squeeze(0)
        .unwrap()
        .transpose(0, 1)
        .unwrap()
        .contiguous()
        .unwrap();
    assert_eq!(
        t.apply(&input).unwrap().to_vec3::<f32>().unwrap(),
        expected.to_vec3::<f32>().unwrap()
    );
}

#[test]
fn int4_merges_unequal_chunks_by_head_and_reuses_the_attention_buffer() {
    let mut c = Cache::compact(&Device::Cpu, 2, 32, 16).unwrap();
    let mut position = 0;
    // Every row has range 15, so Q4_1 represents it exactly. Alternate a full chunk
    // with a shorter one to ensure each head and value uses the correct stride.
    let rows = |start, n, sign: f32| {
        let values = (start..start + n)
            .flat_map(|pos| (0..64).map(move |x| sign * (pos + x / 32 * 1000 + x % 16) as f32))
            .collect::<Vec<_>>();
        Tensor::from_vec(values, (n, 2, 32), &Device::Cpu).unwrap()
    };
    let mut prefix = None;
    for i in 0..35 {
        let n = if i % 2 == 0 { 16 } else { 15 };
        c.write(position, &rows(position, n, 1.), &rows(position, n, -1.))
            .unwrap();
        position += n;
        if i == 17 {
            prefix = Some((c.snapshot(position).unwrap(), position));
        }
    }
    assert_eq!(c.page_count(), 2);
    let mut scratch = Scratch::new(position);
    let mut buffer = None;
    for (cache, end) in [
        (&c, position),
        (&prefix.as_ref().unwrap().0, prefix.as_ref().unwrap().1),
    ] {
        let actual = cache.attention_in(end, &mut scratch).unwrap();
        assert_eq!(*buffer.get_or_insert(actual.id()), actual.id());
        for (side, sign) in [(0, 1.), (1, -1.)] {
            let live = actual
                .get(side)
                .unwrap()
                .narrow(1, 0, end)
                .unwrap()
                .transpose(0, 1)
                .unwrap();
            assert_eq!(
                live.to_vec3::<f32>().unwrap(),
                rows(0, end, sign).to_vec3::<f32>().unwrap()
            );
        }
    }
}

/// Fill every global cache with synthetic rows while the real target, drafter and window buffers
/// remain resident. This checks addressability and attention at capacity, not language quality.
#[test]
#[ignore = "GPU capacity probe: GLIMMER_DEVICE, GLIMMER_GGUF and GLIMMER_DRAFT"]
fn million_token_global_cache() -> CandleResult<()> {
    const N: usize = 1 << 20;
    let name = std::env::var("GLIMMER_DEVICE").unwrap();
    let dev = crate::device::device(crate::device::DeviceKind::parse(&name).unwrap()).unwrap();
    assert!(!dev.is_cpu());
    let fp8 = std::env::var_os("GLIMMER_FP8").is_some();
    let kv = if fp8 { "fp8" } else { "int4" };
    let options = serde_json::json!({"max_tokens":N,"kv_cache":kv,"layer_split":"primary"});
    let body = std::env::var("GLIMMER_GGUF").unwrap();
    let draft = std::env::var("GLIMMER_DRAFT").unwrap();
    let sizes = placement::Sizes::read(Path::new(&body), Some(Path::new(&draft)), None, &dev);
    let (cfg, plan) = placement::plan(&options, &dev, &[], &sizes).unwrap();
    assert!(plan.refused.is_none(), "{:?}", plan.refused);
    eprintln!("{}", plan.text);
    let chunk = cfg.chunk;
    assert_eq!(N % chunk, 0);
    let model = Glimmer::load(Path::new(&body), cfg)
        .unwrap()
        .with_draft(Path::new(&draft))
        .unwrap();
    let mut ctx = model.context().unwrap();
    let globals = ctx
        .caches
        .iter_mut()
        .zip(&model.layers)
        .filter(|(_, layer)| !layer.local)
        .map(|(c, _)| c)
        .collect::<Vec<_>>();
    assert_eq!(globals.len(), 13);
    let mut bytes = 0;
    let start = std::time::Instant::now();
    for cache in globals {
        let d = cache.kv.device().clone();
        let zero = Tensor::zeros((chunk, 2, 128), DType::F32, &d)?;
        let marker = Tensor::full(3f32, (1, 2, 128), &d)?;
        let fill = zero.narrow(0, 0, chunk - 1)?;
        let first = Tensor::cat(&[&marker, &fill], 0)?;
        let last = Tensor::cat(&[&fill, &marker.neg()?], 0)?;
        for pos in (0..N).step_by(chunk) {
            let rows = if pos == 0 {
                &first
            } else if pos + chunk == N {
                &last
            } else {
                &zero
            };
            cache.write(pos, rows, rows)?;
        }
        bytes += cache.bytes();
    }
    // Each 512-element row occupies 16 Q4_1 groups of 20 bytes or 1,024 bytes in the FP16 tail.
    assert_eq!(bytes, 13 * if fp8 { N * 512 } else { (N - chunk) * 320 + chunk * 1024 });
    eprintln!("{bytes} global cache bytes, filled in {:?}", start.elapsed());
    for (i, (cache, layer)) in ctx.caches.iter().zip(&model.layers).enumerate() {
        if layer.local {
            continue;
        }
        let start = std::time::Instant::now();
        let kv = cache.attention_in(N, &mut Scratch::new(N))?;
        // Negative queries should see zeros until the very last key is visible. A positive
        // query finds the first sealed key. The zero gate multiplies each value by 1/2.
        for t in [16usize, 1] {
            let mut queries = vec![-1f32; t * 32 * 128];
            if t > 1 {
                queries[..32 * 128].fill(1.);
            }
            let q = Tensor::from_vec(queries, (t, 32, 128), kv.device())?;
            let gate = Tensor::zeros((t, 32 * 256), DType::F32, kv.device())?;
            let out = candle_nn::fused::attention_gated_selected(&q, &kv, &gate, N - t, 1.0 / 128f32.sqrt(), None, 1)?
                .reshape((t, 32 * 128))?
                .to_vec2::<f32>()?;
            for (j, row) in out.iter().enumerate() {
                let expected = if j + 1 == t {
                    -1.5
                } else if j == 0 {
                    1.5
                } else {
                    0.
                };
                assert!(
                    row.iter().all(|v| (v - expected).abs() < 0.01),
                    "layer {i}, width {t}, row {j}, expected {expected}, got {}",
                    row[0]
                );
            }
        }
        eprintln!("layer {i}, unpack and verify {:?}", start.elapsed());
    }
    Ok(())
}
