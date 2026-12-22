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

use super::*;

#[test]
fn one_decay_three_writes_and_a_scaled_read() -> Result<()> {
    let rule = Rule {
        a: vec![-1.; HEADS],
        dt: vec![0.; HEADS],
        #[cfg(feature = "vulkan")]
        params: None,
    };
    let (h, j) = (7, 19);
    let mut rows = vec![[0.; VALUE]; QUERY];
    rows[h * KEY][j] = 1.;
    let mut state = State {
        rows: Arc::new(rows),
        ..Default::default()
    };
    let branch = state.clone();
    let mut x = vec![0.; ROW];
    x[h * KEY] = 2.;
    x[h * KEY + 1] = -1.;
    let log3 = 3f32.ln();
    for (step, (key, value, logit)) in [(0, 2., 0.), (1, 3., log3), (0, 5., -log3)].into_iter().enumerate() {
        let slot = step * HEADS + h;
        x[QUERY + slot * KEY + key] = 1.;
        x[(1 + WRITES) * QUERY + slot * VALUE + j] = value;
        x[CHANNELS + HEADS + slot] = logit;
    }
    let out = rule.run(&x, &mut state)?.flatten_all()?.to_vec1::<f32>()?;
    // alpha = 0, A = -1, so the prior value halves. The first and third
    // writes address the same key and the middle one an orthogonal key.
    let k = (1.0f32 + 1e-6).sqrt().recip();
    let mut a = 0.5;
    a += k * 0.5 * (2. - k * a);
    let b = k * 0.75 * 3.;
    a += k * 0.25 * (5. - k * a);
    let expected = (2. * a - b) / (5.0f32 + 1e-6).sqrt() / (KEY as f32).sqrt();
    assert!((out[h * VALUE + j] - expected).abs() < 1e-6);
    assert_eq!(out.iter().filter(|v| **v != 0.).count(), 1);
    assert!((state.rows[h * KEY][j] - a).abs() < 1e-6);
    assert!((state.rows[h * KEY + 1][j] - b).abs() < 1e-6);
    assert_eq!(branch.rows[h * KEY][j], 1.);
    Ok(())
}

#[test]
fn prompt_matches_incremental_convolution_and_recurrence() -> Result<()> {
    // Only the projection input and output widths are reduced.
    let device = crate::testdata::test_device();
    let dev = device.as_candle().unwrap_or(&Device::Cpu);
    let matrix = |rows: usize, cols: usize| {
        let data: Vec<_> = (0..rows * cols)
            .map(|i| ((i * 13 + 17) % 47) as f32 / 47. - 0.5)
            .collect();
        Tensor::from_vec(data, (rows, cols), dev)
    };
    let project = |rows| matrix(rows, 3).map(QMatMul::Tensor);
    let layer = Gdp {
        q: project(QUERY)?,
        k: project(WRITES * QUERY)?,
        v: project(WRITES * INNER)?,
        alpha: project(HEADS)?,
        beta: project(WRITES * HEADS)?,
        gate: project(INNER)?,
        output: QMatMul::Tensor(matrix(3, INNER)?),
        conv: matrix(CHANNELS, TAPS)?,
        rule: Rule::new(Tensor::full(-0.7f32, HEADS, dev)?, Tensor::full(0.2f32, HEADS, dev)?)?,
        unit: Tensor::ones(VALUE, DType::F32, dev)?,
        norm: Tensor::ones(INNER, DType::F32, dev)?,
    };
    let x = matrix(5, 3)?;
    let mut batch = State::default();
    let expected = layer.forward(&x, &mut batch)?.to_vec2::<f32>()?;
    assert!(expected.iter().flatten().any(|v| v.abs() > 1e-4));
    // A verification may commit any prefix. The next real input must
    // see the same history as a regular unbatched decode.
    let mut prefix = State::default();
    let _ = layer.forward(&x.narrow(0, 0, 1)?, &mut prefix)?;
    for keep in 1..=3 {
        let (_, steps) = layer.verify(&x.narrow(0, 1, 4)?, &prefix)?;
        let mut resumed = steps.commit(keep)?;
        let out = layer
            .forward(&x.narrow(0, keep + 1, 1)?, &mut resumed)?
            .flatten_all()?
            .to_vec1::<f32>()?;
        for (&a, &b) in expected[keep + 1].iter().zip(&out) {
            assert!((a - b).abs() < 1e-4 * (1. + a.abs()), "resume {keep}: {a} vs {b}");
        }
    }
    let mut decode = State::default();
    for (i, expected) in expected.iter().enumerate() {
        let row = layer
            .forward(&x.narrow(0, i, 1)?, &mut decode)?
            .flatten_all()?
            .to_vec1::<f32>()?;
        for (&a, &b) in expected.iter().zip(&row) {
            assert!((a - b).abs() < 1e-4 * (1. + a.abs()), "token {i}: {a} vs {b}");
        }
    }
    Ok(())
}

#[cfg(feature = "vulkan")]
#[test]
fn vulkan_prompt_and_resumed_state_match_the_cpu() -> Result<()> {
    let device = crate::testdata::test_device();
    let Some(dev @ Device::Vulkan(_)) = device.as_candle() else {
        return Ok(());
    };
    let mut seed = 7u32;
    let mut floats = |n| -> Vec<_> {
        (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                seed as f32 / u32::MAX as f32 * 2. - 1.
            })
            .collect()
    };
    let rule = Rule::new(
        Tensor::from_vec(floats(HEADS).into_iter().map(|x| -x.abs()).collect(), HEADS, dev)?,
        Tensor::from_vec(floats(HEADS), HEADS, dev)?,
    )?;
    let mut cpu = State::default();
    let mut gpu = State::default();
    for n in [1, 17, 512, 1] {
        let rows = floats(n * ROW);
        let expected = rule.run(&rows, &mut cpu)?.flatten_all()?.to_vec1::<f32>()?;
        let x = Tensor::from_vec(rows, (n, ROW), dev)?;
        let out = rule.update(
            &x.narrow(1, 0, CHANNELS)?.contiguous()?,
            &x.narrow(1, CHANNELS, HEADS)?.contiguous()?,
            &x.narrow(1, CHANNELS + HEADS, WRITES * HEADS)?.contiguous()?,
            &mut gpu,
        )?;
        let Some(columns) = &gpu.columns else {
            // Devices without subgroup arithmetic retain the CPU rule.
            assert!(
                !dev.as_vulkan_device()?.cooperative_matrices(),
                "expected GPU recurrence"
            );
            assert!(!gpu.rows.is_empty());
            continue;
        };
        let actual = out.flatten_all()?.to_vec1::<f32>()?;
        let saved = columns.transpose(1, 2)?.contiguous()?.flatten_all()?.to_vec1::<f32>()?;
        for (a, b) in actual
            .iter()
            .zip(&expected)
            .chain(saved.iter().zip(cpu.rows.as_flattened()))
        {
            assert!((a - b).abs() < 2e-5 * (1. + b.abs()), "chunk {n}: {a} vs {b}");
        }
    }
    Ok(())
}
