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

//! Compare both stages to the ordinary Glimmer path with a tiny deterministic CPU model.

use super::super::*;

fn tiny() -> Glimmer {
    let dev = Device::Cpu;
    let weight = |n, seed| {
        let v = (0..n * 4).map(|i| ((i * seed + 3) % 17) as f32 * 0.1 - 0.7).collect();
        QMatMul::Tensor(Tensor::from_vec(v, (n, 4), &dev).unwrap())
    };
    let ones = || Tensor::ones(4, DType::F32, &dev).unwrap();
    let layer = |i: usize| Layer {
        device: dev.clone(),
        local: i.is_multiple_of(2),
        attn_norm: ones(),
        projections: Projections::Separate {
            q: weight(4, i + 1),
            k: weight(4, i + 2),
            v: weight(4, i + 3),
            gate: weight(4, i + 4),
        },
        q_norm: ones(),
        k_norm: ones(),
        o: weight(4, i + 5),
        post_attn: ones(),
        ffn_norm: ones(),
        up: weight(4, i + 6),
        ffn_gate: weight(4, i + 7),
        down: weight(4, i + 8),
        post_ffn: ones(),
    };
    Glimmer {
        shape: Shape {
            d: 4,
            heads: 1,
            kv: 1,
            width: 4,
            eps: 1e-5,
            theta: 10000.,
            window: 5,
            scale: 1.,
            cap: 8.,
            vocab: 16,
        },
        config: Config {
            chunk: 16,
            context: 80,
            ..Config::default()
        },
        embed: weight(16, 5),
        layers: (0..4).map(layer).collect(),
        norm: ones(),
        head: weight(16, 6),
        draft: None,
        metadata: BTreeMap::new(),
    }
}

#[test]
fn rolling_prefill_after_prefix_matches_serial_and_rewinds_only_last_chunk() {
    let model = tiny();
    let mut sequential = model.context().unwrap();
    model.forward(&mut sequential, &[3, 4, 6], false).unwrap();
    let mut piped = sequential.snapshot().unwrap();
    model.resume(&mut piped).unwrap();
    let prompt = (0..51).map(|i| i % 16).collect::<Vec<_>>();
    let bits = |x: Tensor| {
        x.flatten_all()
            .unwrap()
            .to_vec1::<f32>()
            .unwrap()
            .into_iter()
            .map(f32::to_bits)
            .collect::<Vec<_>>()
    };
    let expected = model.prefill(&mut sequential, &prompt, || false).unwrap().unwrap();
    let actual = model.pipeline(&mut piped, &prompt, 2, 8, || false).unwrap().unwrap();
    assert_eq!(bits(actual), bits(expected));
    assert_eq!(piped.position(), 54);
    assert!(piped.rollback(50).is_err());
    piped.rollback(51).unwrap();
    sequential.rollback(51).unwrap();
    assert_eq!(
        bits(model.forward(&mut piped, &[9], false).unwrap()),
        bits(model.forward(&mut sequential, &[9], false).unwrap())
    );
}

#[test]
fn invalid_prompt_is_atomic_and_partial_failures_refuse_reuse() {
    let model = tiny();
    let mut ctx = model.context().unwrap();
    let mut ids = [1; 49];
    ids[48] = 100;
    assert!(model.prefill(&mut ctx, &ids, || false).is_err());
    assert_eq!(ctx.position(), 0);
    ids[48] = 1;
    assert!(model.prefill(&mut ctx, &ids, || true).unwrap().is_none());
    model.forward(&mut ctx, &[2], false).unwrap();
    let caller = std::thread::current().id();
    let result = model.pipeline(&mut ctx, &ids, 2, 8, || {
        assert_eq!(std::thread::current().id(), caller);
        true
    });
    assert!(result.unwrap().is_none());
    assert!(model.forward(&mut ctx, &[2], false).is_err());
    // A malformed cache on either stage simulates a backend error during a write.
    for bad in [0, 2] {
        let mut ctx = model.context().unwrap();
        ctx.caches[bad] = Cache::new(&Device::Cpu, 1, 4, 1, None, 1).unwrap();
        assert!(model.pipeline(&mut ctx, &ids, 2, 8, || false).is_err());
        assert!(model.forward(&mut ctx, &[2], false).is_err());
    }
}

#[test]
fn subdivision_preserves_the_full_rollback_range_at_an_uneven_prefix() {
    let model = tiny();
    let mut ctx = model.context().unwrap();
    model.forward(&mut ctx, &[3; 11], false).unwrap();
    let mut plain = ctx.snapshot().unwrap();
    model.resume(&mut plain).unwrap();
    model.pipeline(&mut ctx, &[6; 16], 2, 8, || false).unwrap().unwrap();
    ctx.rollback(11).unwrap();
    let actual = model.forward(&mut ctx, &[9], false).unwrap();
    let expected = model.forward(&mut plain, &[9], false).unwrap();
    assert_eq!(actual.to_vec2::<f32>().unwrap(), expected.to_vec2::<f32>().unwrap());
}

#[test]
fn only_complete_tiles_split_and_fp8_stays_on_one_side_of_the_limit() {
    let parts = |start, n, kind| {
        let ids = vec![0; n];
        let width = super::pipeline_width(512, n, kind);
        super::pieces(&ids, start, 512, width, kind)
            .map(|(p, original)| (p.len(), original))
            .collect::<Vec<_>>()
    };
    assert_eq!(parts(0, 511, GlobalCache::Native), [(511, 511)]);
    assert_eq!(
        parts(0, 512, GlobalCache::Native),
        [(128, 512), (128, 0), (128, 0), (128, 0)]
    );
    assert_eq!(
        parts(0, 1055, GlobalCache::Native),
        [(256, 512), (256, 0), (256, 512), (256, 0), (31, 31)]
    );
    assert_eq!(parts(0, 1025, GlobalCache::Int4), [(512, 512), (512, 512), (1, 1)]);
    assert_eq!(
        parts(131072 - 255, 1024, GlobalCache::Fp8),
        [(512, 512), (256, 512), (256, 0)]
    );
}

#[test]
fn paired_attention_uses_normalized_queries_and_the_matching_gate() -> CandleResult<()> {
    let mut separate = tiny();
    let mut paired = tiny();
    // Two heads make an accidental [Q0,Q1,G0,G1] layout observable.
    for model in [&mut paired, &mut separate] {
        model.shape.heads = 2;
        model.shape.width = 2;
        model.shape.kv = 2;

        for layer in &mut model.layers {
            layer.q_norm = Tensor::ones(2, DType::F32, &Device::Cpu)?;
            layer.k_norm = layer.q_norm.clone();
        }
    }
    for layer in &mut paired.layers {
        let Projections::Separate {
            q: QMatMul::Tensor(q),
            gate: QMatMul::Tensor(g),
            k: QMatMul::Tensor(k),
            v: QMatMul::Tensor(v),
        } = &layer.projections
        else {
            unreachable!()
        };
        let qg = Tensor::stack(&[q.reshape((2, 2, 4))?, g.reshape((2, 2, 4))?], 1)?.reshape((8, 4))?;
        layer.projections = Projections::Packed {
            qg: QMatMul::Tensor(qg),
            kv: QMatMul::Tensor(Tensor::cat(&[k, v], 0)?),
        };
    }
    let run = |m: &Glimmer| {
        let mut ctx = m.context().unwrap();
        let mut result = Vec::new();
        for ids in [&[1, 3, 5, 7][..], &[8][..]] {
            result.extend(
                m.forward(&mut ctx, ids, true)
                    .unwrap()
                    .flatten_all()
                    .unwrap()
                    .to_vec1::<f32>()
                    .unwrap(),
            );
        }
        result
    };
    let (a, b) = (run(&separate), run(&paired));
    assert_eq!(a.len(), b.len());
    for (x, y) in a.into_iter().zip(b) {
        assert!((x - y).abs() < 1e-5, "{x} vs {y}");
    }
    Ok(())
}

#[cfg(feature = "vulkan")]
fn prompt_ids(n: usize) -> Vec<u32> {
    let mut ids: Vec<u32> = (0..n).map(|i| ((i * 6971 + 1) % 123031) as u32).collect();
    ids[0] = 200000;
    ids[n - 5..].copy_from_slice(&[954, 7963, 323, 11698, 373]);
    ids
}

/// Measure both phases on a single card or with a fixed prefix on the second.
/// Print a digest of all last-row logits for comparison across builds.
#[cfg(feature = "vulkan")]
#[test]
#[ignore = "acceptance: GLIMMER_GGUF on Vulkan, optional GLIMMER_SPLIT and GLIMMER_DRAFT"]
fn vulkan_glimmer_rates() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use crate::ops::{SampleOptions, Sampler};
    use sha2::{Digest, Sha256};
    use std::{env, time::Instant};

    let split = env::var("GLIMMER_SPLIT")
        .ok()
        .map(|v| v.parse::<usize>())
        .transpose()?
        .unwrap_or(0);
    let config = Config {
        device: Device::new_vulkan(0)?,
        second: if split == 0 {
            None
        } else {
            Some((Device::new_vulkan(1)?, split))
        },
        context: 4608,
        chunk: 512,
        ..Config::default()
    };
    let mut model = Glimmer::load(Path::new(&env::var("GLIMMER_GGUF")?), config)?;
    if let Some(path) = env::var_os("GLIMMER_DRAFT") {
        model = model.with_draft(Path::new(&path))?;
    }
    let sync = || -> CandleResult<()> {
        model.config.device.synchronize()?;
        if let Some((dev, _)) = &model.config.second {
            dev.synchronize()?;
        }
        Ok(())
    };
    let opts = SampleOptions {
        temperature: 0.,
        ..SampleOptions::default()
    };
    let drafts = if model.draft.is_some() { 15 } else { 0 };
    for n in [512, 2560] {
        let ids = prompt_ids(n);
        let mut reference = None;
        let mut prompt = Vec::new();
        let mut decode = Vec::new();
        for round in 0..=5 {
            let mut ctx = model.context()?;
            sync()?;
            let start = Instant::now();
            let logits = model.prefill(&mut ctx, &ids, || false)?.unwrap();
            sync()?;
            let prefill = start.elapsed().as_secs_f64();
            let values = logits.flatten_all()?.to_vec1::<f32>()?;
            assert_eq!(values.len(), model.shape.vocab);
            assert!(values.iter().all(|x| x.is_finite()));
            let mut hash = Sha256::new();
            for x in values {
                hash.update(x.to_le_bytes());
            }
            let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
            let mut rng = Sampler::new(7);
            let mut tokens = vec![13796];
            let start = Instant::now();
            while tokens.len() <= 64 {
                tokens.extend(model.step(&mut ctx, *tokens.last().unwrap(), drafts, &opts, &tokens, &mut rng)?);
            }
            sync()?;
            let generated = start.elapsed().as_secs_f64();
            if round == 0 {
                eprintln!("{n} tokens, {split} prefix layers, logits {digest}");
                reference = Some((digest, tokens));
            } else {
                prompt.push(n as f64 / prefill);
                decode.push((tokens.len() - 1) as f64 / generated);
                assert_eq!(reference.as_ref().unwrap(), &(digest, tokens));
            }
        }
        prompt.sort_by(f64::total_cmp);
        decode.sort_by(f64::total_cmp);
        eprintln!(
            "{n} tokens, prompt {:.2} tok/s, decode {:.2} tok/s",
            prompt[2], decode[2]
        );
    }
    eprintln!("Vulkan fallbacks {:?}", candle_core::vulkan::fallback_counts());
    Ok(())
}

/// Compare the exact last logits and the following decode on the same weights and devices.
/// Use a fresh cache each time. The warmup covers both shader sets before the timed runs.
#[cfg(feature = "vulkan")]
#[test]
#[ignore = "acceptance: GLIMMER_GGUF on two Vulkan GPUs, optional GLIMMER_DRAFT and GLIMMER_FP8"]
fn vulkan_pipeline_prompt() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use crate::ops::{SampleOptions, Sampler};
    use std::{env, time::Instant};

    let config = Config {
        device: Device::new_vulkan(0)?,
        second: Some((Device::new_vulkan(1)?, 18)),
        context: 2560 + 2048,
        chunk: 512,
        global_cache: if env::var_os("GLIMMER_FP8").is_some() {
            GlobalCache::Fp8
        } else {
            GlobalCache::Native
        },
        ..Config::default()
    };
    let mut model = Glimmer::load(Path::new(&env::var("GLIMMER_GGUF")?), config)?;
    if let Some(path) = env::var_os("GLIMMER_DRAFT") {
        model = model.with_draft(Path::new(&path))?;
    }
    assert_eq!(model.pipeline_split(), Some(18));
    let sync = || -> CandleResult<()> {
        model.config.device.synchronize()?;
        model.config.second.as_ref().unwrap().0.synchronize()
    };
    let opts = SampleOptions {
        temperature: 0.,
        ..SampleOptions::default()
    };
    for n in [512, 2560] {
        let ids = prompt_ids(n);
        let mut reference = None;
        let mut times = [Vec::new(), Vec::new()];
        for round in 0..4 {
            for pipe in [round % 2 == 1, round % 2 == 0] {
                let mut ctx = model.context()?;
                sync()?;
                let start = Instant::now();
                let logits = if pipe {
                    model.prefill(&mut ctx, &ids, || false)?.unwrap()
                } else {
                    let mut last = None;
                    for chunk in ids.chunks(model.config.chunk) {
                        last = Some(model.forward(&mut ctx, chunk, false)?);
                        sync()?;
                    }
                    last.unwrap()
                };
                sync()?;
                if round > 0 {
                    times[usize::from(pipe)].push(n as f64 / start.elapsed().as_secs_f64());
                }
                assert_eq!(ctx.position(), n);
                let values = logits.flatten_all()?.to_vec1::<f32>()?;
                assert_eq!(values.len(), model.shape.vocab);
                assert!(values.iter().all(|x| x.is_finite()));
                let mut rng = Sampler::new(7);
                let mut tokens = vec![13796];
                for drafts in [0, if model.draft.is_some() { 15 } else { 0 }] {
                    tokens.extend(model.step(&mut ctx, *tokens.last().unwrap(), drafts, &opts, &tokens, &mut rng)?);
                }
                let (expected, decoded) = reference.get_or_insert_with(|| (values.clone(), tokens.clone()));
                let differences = values
                    .iter()
                    .zip(expected.iter())
                    .filter(|(a, b)| a.to_bits() != b.to_bits())
                    .count();
                assert_eq!(differences, 0, "{n} prompt tokens, round {round}, pipeline {pipe}");
                assert_eq!(&tokens, decoded);
            }
        }
        let [serial, pipeline] = times.map(|mut rates| {
            rates.sort_by(f64::total_cmp);
            rates[1]
        });
        eprintln!("{n} tokens, serial {serial:.1} tok/s, pipeline {pipeline:.1} tok/s");
    }
    Ok(())
}
