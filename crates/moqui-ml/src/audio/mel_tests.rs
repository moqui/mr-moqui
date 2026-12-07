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

//! Mel filter banks against torchaudio and librosa, the spectrogram against torchaudio's `MelSpectrogram`, and Whisper's
//! features against transformers' `WhisperFeatureExtractor` as Qwen3-ASR configures it (testdata/gen/audio.py). Filter
//! weights within 1e-6 of librosa's (f64) and 2e-5 of torchaudio's (computed in f32); spectra within 1e-4 relative; log-mel features within 2e-4 absolute (they are scaled to about
//! -1..1). The opt-in test runs Qwen3-ASR's own extractor's output on fox16k.wav, within 1e-3.

use crate::tensor::{Device, Tensor};

use super::*;
use crate::testdata::{assert_close, dir, tensor};

fn bank(scale: MelScale, norm: MelNorm, f_min: f64, f_max: f64) -> Tensor {
    let opts = MelFilterOptions {
        n_freqs: 65,
        f_min,
        f_max: Some(f_max),
        n_mels: 16,
        sample_rate: 16000,
        norm,
        mel_scale: scale,
    };
    mel_filterbank(&opts, &Device::Cpu).unwrap()
}

#[test]
fn filter_banks_match_torchaudio_and_librosa() {
    assert_close(
        &bank(MelScale::Htk, MelNorm::None, 0.0, 8000.0),
        &tensor("audio", "fb_htk"),
        2e-5,
        1e-5,
        "htk",
    );
    assert_close(
        &bank(MelScale::Htk, MelNorm::None, 100.0, 6000.0),
        &tensor("audio", "fb_htk_band"),
        2e-5,
        1e-5,
        "band",
    );
    let slaney = bank(MelScale::Slaney, MelNorm::Slaney, 0.0, 8000.0);
    assert_close(&slaney, &tensor("audio", "fb_slaney"), 1e-6, 1e-5, "librosa slaney");
    assert_close(
        &slaney,
        &tensor("audio", "fb_slaney_torch"),
        2e-5,
        1e-5,
        "torchaudio slaney",
    );
}

#[test]
fn mel_spectrogram_matches_torchaudio() {
    let opts = MelSpectrogramOptions {
        n_fft: 128,
        hop_length: Some(32),
        n_mels: 16,
        ..Default::default()
    };
    let mel = mel_spectrogram(&tensor("audio", "signal"), &opts).unwrap();
    assert_close(&mel, &tensor("audio", "melspec"), 1e-4, 1e-4, "melspec");
}

#[test]
fn whisper_features_match_the_feature_extractor() {
    let feats = whisper_log_mel(&tensor("audio", "signal"), &WhisperFeatureOptions::default()).unwrap();
    assert_close(&feats, &tensor("audio", "whisper"), 2e-4, 0.0, "whisper log-mel");
}

/// 16-bit PCM samples of a WAV file as f32 in -1..1 (enough of the format for the test file).
fn read_wav(path: &std::path::Path) -> (Vec<f32>, u32) {
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(&bytes[..4], b"RIFF");
    let mut at = 12;
    let mut rate = 0;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = &bytes[at + 8..(at + 8 + len).min(bytes.len())];
        if id == b"fmt " {
            assert_eq!(u16::from_le_bytes([body[0], body[1]]), 1, "PCM");
            assert_eq!(u16::from_le_bytes([body[2], body[3]]), 1, "mono");
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            assert_eq!(u16::from_le_bytes([body[14], body[15]]), 16, "16-bit");
        } else if id == b"data" {
            let (pairs, _) = body.as_chunks::<2>();
            let samples = pairs
                .iter()
                .map(|c| f32::from(i16::from_le_bytes(*c)) / 32768.0)
                .collect();
            return (samples, rate);
        }
        at += 8 + len + (len & 1);
    }
    panic!("no data chunk");
}

#[test]
#[ignore = "needs target/ml-ref/audio/fox16k.wav (the fixture's summary is committed)"]
fn qwen3_asr_features_of_fox16k() {
    let root = dir("audio").join("../../../..");
    let (samples, rate) = read_wav(&root.join("target/ml-ref/audio/fox16k.wav"));
    assert_eq!(rate, 16000);
    let n = samples.len();
    let x = Tensor::from_vec(samples, n, &Device::Cpu).unwrap();
    let feats = whisper_log_mel(&x, &WhisperFeatureOptions::default()).unwrap();
    let text = std::fs::read_to_string(dir("audio").join("fox16k_whisper.json")).unwrap();
    let summary: serde_json::Value = serde_json::from_str(&text).unwrap();
    let shape: Vec<usize> = summary["shape"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d.as_u64().unwrap() as usize)
        .collect();
    assert_eq!(feats.dims(), shape.as_slice());
    let flat: Vec<f32> = feats.flatten_all().unwrap().to_vec1().unwrap();
    let stride = summary["stride"].as_u64().unwrap() as usize;
    for (i, expected) in summary["samples"].as_array().unwrap().iter().enumerate() {
        let e = expected.as_f64().unwrap() as f32;
        let a = flat[i * stride];
        assert!((a - e).abs() < 1e-3, "element {}: {a} against {e}", i * stride);
    }
    let mean = flat.iter().map(|&v| f64::from(v)).sum::<f64>() / flat.len() as f64;
    assert!((mean - summary["mean"].as_f64().unwrap()).abs() < 1e-4, "mean {mean}");
}
