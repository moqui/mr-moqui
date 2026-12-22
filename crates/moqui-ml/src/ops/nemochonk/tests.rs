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
//! Geometry and opt-in comparisons with the two public GGUF shards.
use super::*;
use crate::device::{device, DeviceKind};
use crate::tensor::Device as EngineDevice;
use serde_json::json;

#[test]
fn placement_covers_the_target_without_the_draft() {
    assert_eq!((0..40).filter(|&i| routed(i) != 0).count(), 28);
    assert_eq!((0..40).filter(|&i| dense(i) != 0).count(), 4);
    assert_eq!((0..40).map(heads).sum::<usize>(), 8);
    let cpu = EngineDevice::Cpu;
    let (config, p) = placement::plan(&json!({}), &cpu, &[]).unwrap();
    assert_eq!(p.cpu_layers, 28);
    assert_eq!(config.chunk, 512);
    assert_eq!(p.host_experts, 28 * 512 * 2 * 768 * 4096 / 32 * 17u64);
    assert!((0..28).all(|i| config.expert_device(i).is_cpu()));
    for bad in [
        json!({"contexts":2}),
        json!({"prefill_chunk":513}),
        json!({"max_tokens":0}),
        json!({"reserve_mb":-1}),
    ] {
        assert!(placement::plan(&bad, &cpu, &[]).is_err());
    }
}

#[test]
fn stream_mixing_keeps_the_gguf_output_axis() {
    let device = crate::testdata::test_device();
    let dev = device.as_candle().unwrap_or(&Device::Cpu);
    let mix = Tensor::new(&[[0f32, 0., 1.], [1., 0., 0.], [0., 1., 0.]], dev).unwrap();
    let read = Read {
        projection: Tensor::zeros((3, 1), candle_core::DType::F32, dev).unwrap(),
        norm: Tensor::zeros(3072, candle_core::DType::F32, dev).unwrap(),
    };
    let branch = Residual {
        read,
        mix: mix.t().unwrap().contiguous().unwrap(),
        write: Tensor::new(&[[2f32, 1., -1.]], dev).unwrap(),
    };
    let streams = Tensor::new(&[[1f32, 2., 3.], [4., 5., 6.]], dev).unwrap();
    let x = Tensor::new(&[[10f32, 20.]], dev).unwrap();
    assert_eq!(
        branch.update(&streams, &x).unwrap().to_vec2::<f32>().unwrap(),
        [[23., 11., -8.], [46., 24., -15.]]
    );
}

#[test]
#[ignore = "acceptance: NEMOCHONK_GGUF, optional NEMOCHONK_SECOND and MOQUI_ML_TEST_DEVICE"]
fn real_nemochonk() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::{env, time::Instant};
    let path = env::var("NEMOCHONK_GGUF")?;
    let second = path.replace("-00001-of-00002.", "-00002-of-00002.");
    let dev = device(DeviceKind::parse(
        &env::var("MOQUI_ML_TEST_DEVICE").unwrap_or_else(|_| "cpu".into()),
    )?)?;
    let options =
        json!({"second_device":env::var("NEMOCHONK_SECOND").unwrap_or_else(|_|"none".into()),"max_tokens":65536});
    let (cfg, plan) = placement::plan(&options, &dev, &[])?;
    assert!(plan.refused.is_none(), "{:?}", plan.refused);
    eprintln!("{}", plan.text);
    let m = NemoChonk::load([Path::new(&path), Path::new(&second)], cfg, true)?;
    let tokenizer = crate::tokenizer::Tokenizer::from_gguf(&m.metadata)?;
    // llama.cpp 471dec1 /tokenize with add_special=false, parse_special=true.
    let ids = tokenizer.encode(
        r#"<s>[MODEL_SETTINGS]{"reasoning_effort": "low"}[/MODEL_SETTINGS][INST]The capital of France is[/INST]"#,
        false,
    )?;
    assert_eq!(
        ids,
        [
            1, 36, 3745, 69242, 1322, 7435, 1719, 1449, 1557, 1418, 2358, 23665, 37, 3, 2599, 9056, 1398, 10188, 1460,
            4
        ]
    );
    let next = |ctx: &mut Context, input: &[u32]| -> std::result::Result<u32, Box<dyn std::error::Error>> {
        let logits = m.prefill(ctx, input, || false)?.unwrap();
        let scores = logits.flatten_all()?.to_vec1::<f32>()?;
        assert_eq!(scores.len(), 262144);
        assert!(scores.iter().all(|x| x.is_finite()));
        Ok(scores.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0 as u32)
    };
    let mut ctx = m.context();
    let mut output = vec![next(&mut ctx, &ids)?];
    for _ in 1..8 {
        output.push(next(&mut ctx, &output[output.len() - 1..])?);
    }
    eprintln!("greedy {output:?}");
    assert_eq!(&output[..3], [34, 1073, 2731]);
    if let Ok(rates) = env::var("NEMOCHONK_RATES") {
        let sizes = match rates.as_str() {
            "512" => &[512][..],
            "2560" => &[2560][..],
            _ => &[512, 2560][..],
        };
        for &n in sizes {
            let ids: Vec<_> = (0..n).map(|i| (i * 6971 + 1) % 123031).collect();
            for round in 0..=3 {
                let mut ctx = m.context();
                let t = Instant::now();
                let mut id = next(&mut ctx, &ids)?;
                let pp = n as f64 / t.elapsed().as_secs_f64();
                let mut decode = [0; 64];
                let t = Instant::now();
                for token in &mut decode {
                    *token = id;
                    id = next(&mut ctx, &[id])?;
                }
                eprintln!(
                    "round {round} tokens {n} prompt {pp:.2} decode {:.2} tok/s",
                    64. / t.elapsed().as_secs_f64()
                );
                // The experts depend on each token. Give a reference
                // benchmark the same 64 inputs when comparing decode.
                if round == 1 {
                    eprintln!("decode inputs {n} {decode:?}");
                }
            }
        }
    }
    Ok(())
}
